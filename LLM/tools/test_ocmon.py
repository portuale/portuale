#!/usr/bin/env python3
"""Regression checks for scope/ocmon.sh, the log+scope verdict watcher.

Run: python3 -m pytest LLM/tools/test_ocmon.py

Every case runs the script with `--no-scope`, so the tests need neither
systemd nor a real worker: they pin the log-reading contract only. The
scope paths (STOPPED, NO-SCOPE) are exercised with a slug that has no
scope; the case only needs `systemctl --user is-active` to answer
"inactive", which is also true without a user manager.
"""

import os
import subprocess
import time
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "scope" / "ocmon.sh"


def run(log, *args, timeout=15):
    return subprocess.run(
        ["bash", str(SCRIPT), "testslug", str(log), "--poll", "0.1", *args],
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def test_done_on_the_last_nonempty_line_exits_zero(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("working\nall good\n\nDONE\n\n")
    result = run(log, "--no-scope", "--max", "5")
    assert result.returncode == 0
    assert result.stdout.startswith("DONE testslug")


@pytest.mark.parametrize("last", ["DONE", "Status: DONE", "Status: DONE_WITH_CONCERNS"])
def test_every_terminal_done_spelling_exits_zero(tmp_path, last):
    log = tmp_path / "worker.log"
    log.write_text("report written\n\n" + last + "\n")
    result = run(log, "--no-scope", "--max", "5")
    assert result.returncode == 0
    assert result.stdout.startswith("DONE testslug")


def test_done_in_the_middle_does_not_finish(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("DONE\nstill writing more\n")
    result = run(log, "--no-scope", "--max", "1", "--stale", "60")
    assert result.returncode == 5
    assert result.stdout.startswith("TIMEOUT testslug")


def test_custom_done_marker_is_honoured(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("REPORT OK\n")
    result = run(log, "--no-scope", "--done", "^REPORT OK$", "--max", "5")
    assert result.returncode == 0
    assert result.stdout.startswith("DONE testslug")


def watch_and_append(log, line, *args):
    """Start the monitor, append one line while it is armed, return its result."""
    proc = subprocess.Popen(
        ["bash", str(SCRIPT), "testslug", str(log), "--no-scope",
         "--poll", "0.1", "--max", "10", *args],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    time.sleep(0.4)
    with open(log, "a") as handle:
        handle.write(line)
    out, _ = proc.communicate(timeout=15)
    return proc.returncode, out


def test_a_custom_failure_marker_on_the_last_line_exits_one(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("step 1\n")
    code, out = watch_and_append(log, "ERROR: build failed\n", "--fail", "^ERROR")
    assert code == 1
    assert out.startswith("FAILED testslug")
    assert "ERROR: build failed" in out


def test_blocked_status_exits_one(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("cannot decide\n")
    code, out = watch_and_append(log, "\nStatus: BLOCKED\n")
    assert code == 1
    assert out.startswith("FAILED testslug")


def test_a_red_phase_line_does_not_fail_a_worker_that_finishes(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("FAILED test_x - assert 1 == 2\nthread 'main' panicked at src/x.rs:3\n")
    code, out = watch_and_append(log, "report written\nDONE\n")
    assert code == 0
    assert out.startswith("DONE testslug")


def test_a_terminal_failure_already_in_the_log_fires_at_once(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("report\n\nStatus: BLOCKED\n")
    result = run(log, "--no-scope")
    assert result.returncode == 1
    assert result.stdout.startswith("FAILED testslug")


def test_stale_log_exits_two(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("started\n")
    old = time.time() - 30
    os.utime(log, (old, old))
    result = run(log, "--no-scope", "--stale", "2", "--max", "10")
    assert result.returncode == 2
    assert result.stdout.startswith("STALE testslug")
    assert "unchanged" in result.stdout


def test_empty_log_uses_the_longer_first_output_grace(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("")
    result = run(log, "--no-scope", "--empty", "1", "--stale", "60", "--max", "10")
    assert result.returncode == 2
    assert result.stdout.startswith("STALE testslug")
    assert "empty" in result.stdout


def test_timeout_exits_five(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("started\n")
    result = run(log, "--no-scope", "--stale", "60", "--max", "1")
    assert result.returncode == 5
    assert result.stdout.startswith("TIMEOUT testslug")


def test_done_appended_while_watching_exits_zero(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("working\n")
    code, out = watch_and_append(log, "DONE\n")
    assert code == 0
    assert out.startswith("DONE testslug")


def test_a_missing_scope_reports_no_scope_after_the_grace(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("x\n")
    result = subprocess.run(
        ["bash", str(SCRIPT), "no-such-scope-for-ocmon", str(log),
         "--poll", "0.1", "--grace", "1", "--max", "10"],
        capture_output=True,
        text=True,
        timeout=15,
    )
    assert result.returncode == 6
    assert result.stdout.startswith("NO-SCOPE no-such-scope-for-ocmon")


def test_a_job_that_ends_before_the_first_scope_check_is_stopped(tmp_path):
    log = tmp_path / "worker.log"
    log.write_text("")
    proc = subprocess.Popen(
        ["bash", str(SCRIPT), "no-such-scope-for-ocmon", str(log),
         "--poll", "0.1", "--grace", "1", "--max", "10"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    time.sleep(0.4)
    log.write_text("worked, then exited\n")
    out, _ = proc.communicate(timeout=15)
    assert proc.returncode == 4
    assert out.startswith("STOPPED no-such-scope-for-ocmon")


def test_wrong_arguments_exit_64(tmp_path):
    result = subprocess.run(
        ["bash", str(SCRIPT), "slug"], capture_output=True, text=True, timeout=5
    )
    assert result.returncode == 64


def test_help_exits_zero():
    result = subprocess.run(
        ["bash", str(SCRIPT), "--help"], capture_output=True, text=True, timeout=5
    )
    assert result.returncode == 0
    assert "usage: ocmon.sh" in result.stdout
