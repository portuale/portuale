#!/usr/bin/python3 -I
"""Drives host Portage dispatch-conf on a scratch root through a pty.
usage: portage_dispatch.py ROOT ANSWERS LOGPREFIX"""
import os, pty, re, subprocess, sys, select, time
root, answers, logp = sys.argv[1:4]
conf = f"{root}.dispatch-conf.conf"
open(conf, "w").write(
    f"archive-dir={root}.archive\nlog-file={root}.log\nuse-rcs=no\n"
    "diff=\"diff -Nu '%s' '%s'\"\npager=\"\"\nreplace-cvs=yes\nreplace-wscomments=no\n"
    "replace-unmodified=no\nignore-previously-merged=no\n"
    "merge=\"sdiff --suppress-common-lines --output='%s' '%s' '%s'\"\n")
env = dict(os.environ, ROOT=root, TERM="xterm", CONFIG_PROTECT="", PAGER="cat")
cmd = ["unshare", "-Urm", "sh", "-c",
       f"mount --bind '{conf}' /etc/dispatch-conf.conf && exec dispatch-conf /etc/ssl/certs"]
pid, fd = pty.fork()
if pid == 0:
    os.execvpe(cmd[0], cmd, env)
buf = b""
ans = list(answers)
while True:
    r, _, _ = select.select([fd], [], [], 20)
    if not r:
        break
    try:
        d = os.read(fd, 65536)
    except OSError:
        break
    if not d:
        break
    buf += d
    if buf.rstrip().endswith(b"look-merge:") and ans:
        time.sleep(0.7)
        os.write(fd, ans.pop(0).encode())
        buf += b"\n<<answer sent>>\n"
import signal
try:
    os.kill(pid, signal.SIGKILL)
except OSError:
    pass
_, st = os.waitpid(pid, 0)
open(logp + ".screen", "wb").write(buf)
print("exit", os.waitstatus_to_exitcode(st), "unanswered", len(ans))
