#!/usr/bin/env python3
"""S0b overhead probe for backlog #947: cost of a thick-Manifest tree check.

For every installed package (``/var/db/pkg/*/*``) take its package
directory in its recorded repository and hash every file there the way a
thick Manifest requires (the repository's own ``manifest-hashes``), plus
one ``os.walk`` of the directory. Records per package: file count,
bytes, wall time.

Warm cache only: run this script twice back to back and keep the second
run. Never touch ``/proc/sys/vm/drop_caches``. Cold cache is not
measured.

Run with ``python3 -I`` (isolated, no user site packages).

Output: JSON on stdout with ``packages`` rows and a ``summary``.
"""

import configparser
import hashlib
import json
import os
import sys
import time

PKG_DB = "/var/db/pkg"
REPOS_CONF_DIR = "/etc/portage/repos.conf"
CHUNK = 64 * 1024


def repo_locations():
    """Map repo name -> location from repos.conf files."""
    parser = configparser.ConfigParser()
    # Keep option case as-is; keys are lower-case anyway.
    parser.optionxform = str
    if os.path.isdir(REPOS_CONF_DIR):
        for name in sorted(os.listdir(REPOS_CONF_DIR)):
            path = os.path.join(REPOS_CONF_DIR, name)
            if os.path.isfile(path) and (
                name.endswith(".conf") or name == "repos.conf"
            ):
                try:
                    parser.read(path)
                except configparser.Error:
                    continue
    else:
        parser.read(REPOS_CONF_DIR)
    out = {}
    for section in parser.sections():
        if section == "DEFAULT":
            continue
        loc = parser[section].get("location")
        if loc:
            out[section] = loc.strip()
    return out


def layout_hashes(repo_root):
    """The repo's manifest-hashes, upper-cased; default BLAKE2B SHA512."""
    try:
        with open(os.path.join(repo_root, "metadata/layout.conf")) as f:
            text = f.read()
    except OSError:
        return ["BLAKE2B", "SHA512"]
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, _, value = line.partition("=")
        if key.strip() == "manifest-hashes":
            hashes = [t.upper() for t in value.split()]
            if hashes:
                return hashes
    return ["BLAKE2B", "SHA512"]


def thick_files(pkg_dir):
    """Files a thick Manifest would list (mirrors ebuild_digest)."""
    out = []
    try:
        top = sorted(os.listdir(pkg_dir))
    except OSError:
        return out
    for name in top:
        if name.startswith(".") or name == "Manifest":
            continue
        path = os.path.join(pkg_dir, name)
        try:
            if not os.path.isfile(path) or os.path.islink(path) and False:
                # Symlinks to files still count as files for hashing;
                # only non-files (dirs) are skipped here.
                if not os.path.isfile(path):
                    continue
        except OSError:
            continue
        if os.path.isfile(path):
            out.append(path)
    files_dir = os.path.join(pkg_dir, "files")
    for root, dirs, files in os.walk(files_dir, followlinks=True):
        # Mirror the digest walk: skip dot names and CVS, in place so
        # walk does not descend into them.
        dirs[:] = sorted(
            d for d in dirs if not d.startswith(".") and d != "CVS"
        )
        for name in sorted(files):
            if name.startswith(".") or name.startswith("digest-"):
                continue
            out.append(os.path.join(root, name))
    return out


def hash_files(paths, algos):
    """Hash every path with each algo; returns total bytes."""
    total = 0
    for path in paths:
        try:
            with open(path, "rb") as f:
                hashers = []
                for algo in algos:
                    if algo == "BLAKE2B":
                        hashers.append(hashlib.blake2b())
                    elif algo == "SHA512":
                        hashers.append(hashlib.sha512())
                    else:
                        # Only the host's two hashes are timed; any other
                        # name falls back to hashlib when available.
                        try:
                            hashers.append(hashlib.new(algo.lower()))
                        except (ValueError, TypeError):
                            pass
                while True:
                    chunk = f.read(CHUNK)
                    if not chunk:
                        break
                    total += len(chunk)
                    for h in hashers:
                        h.update(chunk)
                for h in hashers:
                    h.hexdigest()
        except OSError:
            continue
    return total


def find_pkg_dir(repo_root, category, pf):
    """Longest package-dir name that is a dash-prefix of PF."""
    cat_dir = os.path.join(repo_root, category)
    try:
        names = os.listdir(cat_dir)
    except OSError:
        return None
    best = None
    for name in names:
        if pf == name or pf.startswith(name + "-"):
            if best is None or len(name) > len(best):
                best = name
    if best is None:
        return None
    candidate = os.path.join(cat_dir, best)
    return candidate if os.path.isdir(candidate) else None


def main():
    repos = repo_locations()
    rows = []
    missing_repo = 0
    missing_dir = 0
    for category in sorted(os.listdir(PKG_DB)):
        cat_path = os.path.join(PKG_DB, category)
        if not os.path.isdir(cat_path) or category.startswith("."):
            continue
        for pf in sorted(os.listdir(cat_path)):
            vdb = os.path.join(cat_path, pf)
            if not os.path.isdir(vdb):
                continue
            try:
                with open(os.path.join(vdb, "repository")) as f:
                    repo_name = f.read().strip().split()[0]
            except (OSError, IndexError):
                repo_name = ""
            try:
                with open(os.path.join(vdb, "CATEGORY")) as f:
                    cat = f.read().strip().split()[0]
            except (OSError, IndexError):
                cat = category
            repo_root = repos.get(repo_name)
            if repo_root is None or not os.path.isdir(repo_root):
                missing_repo += 1
                rows.append(
                    {
                        "cpv": f"{cat}/{pf}",
                        "repo": repo_name,
                        "status": "no-repo",
                    }
                )
                continue
            pkg_dir = find_pkg_dir(repo_root, cat, pf)
            if pkg_dir is None:
                missing_dir += 1
                rows.append(
                    {
                        "cpv": f"{cat}/{pf}",
                        "repo": repo_name,
                        "status": "no-pkgdir",
                    }
                )
                continue
            algos = layout_hashes(repo_root)
            start = time.perf_counter()
            paths = thick_files(pkg_dir)
            file_count = len(paths)
            byte_count = hash_files(paths, algos)
            wall = time.perf_counter() - start
            rows.append(
                {
                    "cpv": f"{cat}/{pf}",
                    "repo": repo_name,
                    "status": "ok",
                    "files": file_count,
                    "bytes": byte_count,
                    "wall_s": wall,
                    "hashes": algos,
                }
            )
    timed = [r for r in rows if r.get("status") == "ok"]
    walls = sorted(r["wall_s"] for r in timed)
    total = sum(walls)
    n = len(walls)

    def pct(p):
        if not walls:
            return 0.0
        idx = min(n - 1, int(p * n))
        return walls[idx]

    biggest = sorted(timed, key=lambda r: r["wall_s"], reverse=True)[:5]
    summary = {
        "installed": len(rows),
        "measured": n,
        "missing_repo": missing_repo,
        "missing_pkgdir": missing_dir,
        "total_wall_s": total,
        "median_wall_s": pct(0.50),
        "p95_wall_s": pct(0.95),
        "max_wall_s": max(walls) if walls else 0.0,
        "total_files": sum(r["files"] for r in timed),
        "total_bytes": sum(r["bytes"] for r in timed),
        "largest_five": [
            {
                "cpv": r["cpv"],
                "files": r["files"],
                "bytes": r["bytes"],
                "wall_s": r["wall_s"],
            }
            for r in biggest
        ],
    }
    json.dump({"packages": rows, "summary": summary}, sys.stdout, indent=1)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
