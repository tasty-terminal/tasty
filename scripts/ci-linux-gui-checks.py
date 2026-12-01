"""Own the Linux GUI Cargo processes for one Actions step."""

import ctypes
import errno
import os
from pathlib import Path
import re
import signal
import subprocess
import time


FIRST_TEST = re.compile(rb"(?m)^[ \t]*Running unittests ")
CLIPPY = ["cargo", "clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"]
TRACE = []


def event(template, *values):
    try:
        TRACE.append(("[ci-gui] " + template.format(*values) + "\n").encode())
    except MemoryError:
        # Diagnostics are optional, including during signal delivery and wait.
        return


def publish(chunks):
    # Reporting cannot interrupt signals or waits. The timestamps are taken
    # at the events, independently of when Actions reads stdout.
    try:
        for chunk in chunks:
            remaining = memoryview(chunk)
            while remaining:
                remaining = remaining[os.write(1, remaining):]
    except (OSError, MemoryError):
        return


def interrupted_logs(directory, names):
    for name in names:
        yield f"::group::{name} (interrupted)\n".encode()
        try:
            with (directory / f"gui-{name}.log").open("rb") as source:
                while chunk := source.read(64 * 1024):
                    yield chunk
        except (OSError, MemoryError) as error:
            yield f"[ci-gui] log_replay_failed={name}: {error}\n".encode()
        yield b"\n::endgroup::\n"


def launch(processes, name, command, directory):
    event("start={} monotonic={:.3f}", name, time.monotonic())
    with (directory / f"gui-{name}.log").open("wb") as log:
        try:
            processes[name] = subprocess.Popen(
                command, stdout=log, stderr=subprocess.STDOUT, start_new_session=True
            )
        except OSError as error:
            log.write(f"{command[0]}: {error}\n".encode())
            processes[name] = None


def exit_code(process):
    if process is None:
        return 127
    # Keep the exited session leader unreaped until all group operations are done.
    info = os.waitid(os.P_PID, process.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
    if info is None:
        return None
    return info.si_status if info.si_code == os.CLD_EXITED else 128 + info.si_status


def unit_running(process, log, interrupted):
    if process is None:
        return False
    with log.open("rb") as source:
        partial = b""
        while not interrupted() and exit_code(process) is None:
            reap_exited_adopted({process.pid})
            data = source.read(64 * 1024)
            if data:
                data = partial + data
                if FIRST_TEST.search(data):
                    return True
                partial = data.rsplit(b"\n", 1)[-1][-256:]
            else:
                time.sleep(0.05)
    return False


def live_groups(processes):
    owned = {str(process.pid).encode(): process.pid for process in processes}
    live = set()
    for entry in Path("/proc").iterdir():
        if not entry.name.isdecimal():
            continue
        try:
            fields = (entry / "stat").read_bytes().rpartition(b") ")[2].split()
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue
        if len(fields) >= 3 and fields[0] not in {b"Z", b"X"} and fields[2] in owned:
            live.add(owned[fields[2]])
    return live


def signal_groups(groups, sig):
    for group in sorted(groups):
        try:
            os.killpg(group, sig)
        except ProcessLookupError:
            continue
        event("cleanup_signal={} pgid={}", sig.value, group)


def enable_subreaper():
    try:
        signal_pidfd(os.getpid(), 0)
    except (AttributeError, OSError) as error:
        raise RuntimeError("Linux pidfd support is required before launching GUI checks") from error
    # PR_SET_CHILD_SUBREAPER applies only to this process. Orphaned descendants
    # come back here even if a test creates another process group or session.
    if ctypes.CDLL(None, use_errno=True).prctl(36, 1, 0, 0, 0) != 0:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))


def signal_pidfd(pid, sig):
    fd = os.pidfd_open(pid)
    try:
        signal.pidfd_send_signal(fd, sig)
    finally:
        os.close(fd)


def direct_children():
    return map(int, Path(f"/proc/self/task/{os.getpid()}/children").read_text().split())


def reap_exited_adopted(leaders):
    # An adopted zombie must not keep a test-owned process group alive while
    # the tests themselves are waiting for it to disappear.
    for pid in direct_children():
        if pid not in leaders:
            try:
                os.waitpid(pid, os.WNOHANG)
            except ChildProcessError:
                continue


def reap_adopted():
    deadline = time.monotonic() + 2
    signalled = {}
    while True:
        try:
            while pid := os.waitpid(-1, os.WNOHANG)[0]:
                signalled.pop(pid, None)
        except ChildProcessError:
            return
        now = time.monotonic()
        sig = signal.SIGTERM if now < deadline else signal.SIGKILL
        for pid in direct_children():
            if signalled.get(pid) == sig:
                continue
            try:
                # Confirm direct parenthood. An exited child holds its PID until
                # this thread waits, and the pidfd pins the signal's identity.
                if os.waitid(os.P_PID, pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is not None:
                    continue
                try:
                    signal_pidfd(pid, sig)
                except OSError as error:
                    if error.errno not in {errno.ENOSYS, errno.EMFILE, errno.ENFILE}:
                        raise
                    # waitid proved this is our child; there is no other
                    # waiter to release the PID even if it exits here.
                    os.kill(pid, sig)
                signalled[pid] = sig
                event("cleanup_signal={} adopted_pid={}", sig.value, pid)
            except (ChildProcessError, ProcessLookupError):
                continue
        if now >= deadline + 2:
            raise RuntimeError("adopted GUI check children did not exit after SIGKILL")
        time.sleep(0.05)


def reap(processes):
    if not processes:
        return
    groups = live_groups(processes)
    if groups:
        signal_groups(groups, signal.SIGTERM)
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline and (groups := live_groups(processes)):
            time.sleep(0.05)
        signal_groups(live_groups(processes), signal.SIGKILL)
    for process in processes:
        process.wait()
    reap_adopted()


def collect_results(processes, results):
    for name, process in processes.items():
        if name in results:
            continue
        code = exit_code(process)
        if code is not None:
            results[name] = code
            event("end={} rc={} monotonic={:.3f}", name, code, time.monotonic())


def run_checks():
    directory = Path(os.environ["RUNNER_TEMP"])
    output = Path(os.environ["GITHUB_OUTPUT"])
    os.environ["CARGO_TERM_COLOR"] = "never"
    unit_command = [
        "env", "-u", "WAYLAND_DISPLAY", "xvfb-run", "-a", "-e", str(directory / "xvfb-gui-unit.log"),
        "--server-args=-screen 0 1920x1080x24 -noreset",
        "cargo", "test", "--workspace", "--lib", "--bins", "--locked", "--no-fail-fast",
    ]
    stopped = 0

    def interrupt(signum, _frame):
        nonlocal stopped
        stopped = signum

    for signum in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(signum, interrupt)
    enable_subreaper()
    processes = {}
    results = {}
    try:
        launch(processes, "unit", unit_command, directory)
        running = unit_running(processes["unit"], directory / "gui-unit.log", lambda: stopped)
        collect_results(processes, results)
        if not stopped:
            event("clippy_ready={} monotonic={:.3f}",
                  "unit_execution" if running else "unit_exit", time.monotonic())
            launch(processes, "clippy", CLIPPY, directory)
        leaders = {process.pid for process in processes.values() if process is not None}
        while not stopped and len(results) != len(processes):
            collect_results(processes, results)
            reap_exited_adopted(leaders)
            if len(results) != len(processes):
                time.sleep(0.05)
    finally:
        owned_processes = [process for process in processes.values() if process is not None]
        try:
            collect_results(processes, results)
        finally:
            reap(owned_processes)

    if stopped:
        for name, process in processes.items():
            if name not in results:
                code = process.returncode
                results[name] = code if code >= 0 else 128 - code
                event("end={} rc={} monotonic={:.3f}", name, results[name], time.monotonic())
        if "clippy" not in processes:
            event("clippy=not_started")
        event("interrupted signal={}", stopped)
        publish(TRACE)
        TRACE.clear()
        publish(interrupted_logs(directory, processes))
        return 128 + stopped
    with output.open("a", encoding="utf-8") as destination:
        for name, code in results.items():
            destination.write(f"{name}_rc={code}\n")
    return 0


def main():
    try:
        return run_checks()
    finally:
        publish(TRACE)


if __name__ == "__main__":
    raise SystemExit(main())
