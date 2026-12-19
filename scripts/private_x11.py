"""Private X11 sessions shared by the Blender benchmark and window workflows."""
import os
from pathlib import Path
import secrets
import select
import subprocess
import time


def stop_owned(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def owned_process(stack, command, env, log):
    stream = stack.enter_context(log.open("wb"))
    process = subprocess.Popen(command, env=env, stdout=stream, stderr=subprocess.STDOUT)
    stack.callback(stop_owned, process)
    return process


def free_display_number():
    """Skip display numbers already claimed by existing runners or Xvfb."""
    sockets = Path("/tmp/.X11-unix")
    locks = Path("/tmp")
    for number in range(0, 1000):
        if (not (sockets / f"X{number}").exists()
                and not (locks / f".X{number}-lock").exists()):
            return number
    raise RuntimeError("No free private X11 display number")


def read_displayfd_line(read_fd, expected, deadline, wait=None, read_chunk=None):
    """Read Xvfb's display line through its newline before closing the pipe."""
    # Xorg writes the number and its newline in two separate calls to
    # displayfd, then closes that descriptor. Closing the read end after only
    # the digits makes the second write fail with EPIPE and kills Xvfb.
    wait = wait or (lambda remaining: select.select([read_fd], [], [], remaining)[0])
    read_chunk = read_chunk or (lambda: os.read(read_fd, 64))
    line = bytearray()
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not wait(remaining):
            raise RuntimeError("Private Xvfb allocation timed out")
        chunk = read_chunk()
        if not chunk:
            raise RuntimeError("Private Xvfb closed displayfd before a complete line")
        line.extend(chunk)
        if len(line) > 64:
            raise RuntimeError("Private Xvfb display line exceeds its bounded length")
        if b"\n" not in line:
            continue
        number, trailing = bytes(line).split(b"\n", 1)
        if trailing:
            raise RuntimeError("Private Xvfb sent data after the display line")
        try:
            text = number.decode("ascii")
        except UnicodeDecodeError as error:
            raise RuntimeError("Private Xvfb sent a non-ASCII display line") from error
        if not text.isdecimal() or text != str(expected):
            raise RuntimeError("Private Xvfb display number differs from the allocation")
        return text


def start_server(stack, lane, *, environment=None):
    """Return only an authenticated display that our live Xvfb allocated."""
    authority = lane / "private.xauth"
    authority.touch(mode=0o600, exist_ok=False)
    allocated = free_display_number()
    cookie = secrets.token_hex(16)
    subprocess.run(["xauth", "-f", str(authority), "-q"],
                   input=f"add :{allocated} . {cookie}\n", text=True,
                   check=True, capture_output=True, timeout=10, env=environment)
    read_fd, write_fd = os.pipe()
    try:
        log = stack.enter_context((lane / "xvfb.log").open("wb"))
        deadline = time.monotonic() + 20
        server = subprocess.Popen(
            ["Xvfb", f":{allocated}", "-displayfd", str(write_fd), "-screen", "0", "1600x1100x24",
             "-nolisten", "tcp", "-noreset", "-auth", str(authority)],
            pass_fds=(write_fd,), stdout=log, stderr=subprocess.STDOUT, env=environment)
        stack.callback(stop_owned, server)
        os.close(write_fd)
        write_fd = None
        number = read_displayfd_line(read_fd, allocated, deadline)
        if server.poll() is not None:
            raise RuntimeError("Private Xvfb allocation failed")
    finally:
        os.close(read_fd)
        if write_fd is not None:
            os.close(write_fd)
    display = ":" + number
    env = dict(os.environ if environment is None else environment,
               DISPLAY=display, XAUTHORITY=str(authority), XDG_SESSION_TYPE="x11")
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("SESSION_MANAGER", None)
    env.pop("DBUS_SESSION_BUS_ADDRESS", None)
    return env, server


def launch_desktop(stack, lane):
    env, server = start_server(stack, lane)
    manager = owned_process(stack, ["openbox", "--sm-disable"], env, lane / "openbox.log")
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if manager.poll() is not None or server.poll() is not None:
            print(f"private_desktop_exit xvfb={server.poll()} openbox={manager.poll()}", flush=True)
            for log_name in ("xvfb.log", "openbox.log"):
                print(log_name + "\n" + (lane / log_name).read_text(errors="replace")[-2000:], flush=True)
            raise RuntimeError("Private X11 desktop exited")
        if subprocess.run(["wmctrl", "-m"], env=env, capture_output=True, timeout=5).returncode == 0:
            return env
        time.sleep(0.05)
    raise RuntimeError("Private window manager did not become ready")
