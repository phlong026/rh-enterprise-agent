"""Track only the processes started by one installation check. Python standard library."""
import ctypes
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


def is_recheck(arg):
    prefix = "--trial-recheck="
    suffix = arg[len(prefix):]
    return (arg.startswith(prefix) and 1 <= len(suffix) <= 10 and suffix.isascii() and
            suffix.isdecimal() and suffix[0] != "0" and int(suffix) <= 0xffffffff)


def run(argv, cwd, env, timeout=180):
    started = time.monotonic()
    if os.name == "nt":
        result = _windows(argv, cwd, env, timeout)
    elif sys.platform == "darwin":
        result = _macos(argv, cwd, env, timeout)
    else:
        raise OSError("仅支持 macOS 和 Windows")
    result["duration_ms"] = round(1000 * (time.monotonic() - started))
    return result


def _macos(argv, cwd, env, timeout):
    # The normal app and all its Node workers inherit this private process group.
    with tempfile.TemporaryFile(dir=cwd) as errors:
        proc = subprocess.Popen(argv, env=env, cwd=cwd, start_new_session=True,
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=errors)
        deadline = time.monotonic() + timeout
        try:
            while True:
                pid, status, usage = os.wait4(proc.pid, os.WNOHANG)
                if pid:
                    proc.returncode = os.waitstatus_to_exitcode(status)
                    break
                if time.monotonic() >= deadline:
                    raise TimeoutError("安装自检超时")
                time.sleep(.02)
            try:
                os.killpg(proc.pid, 0)  # Signal 0 checks existence without signalling.
            except ProcessLookupError:
                pass
            else:
                raise RuntimeError("应用退出后本次进程组仍有子进程")
        except BaseException:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            if proc.returncode is None:
                proc.wait(timeout=10)
            raise
        errors.seek(0)
        return {"exit_code": proc.returncode, "pid": proc.pid, "tree_empty": True,
                "tracker": "macos-process-group", "max_rss_bytes": usage.ru_maxrss,
                "stderr": errors.read(4096).decode("utf8", errors="replace")}


def job_count(read_counts, flag, exit_code, grace=2):
    """Allow the job's active count to settle after the worker exits, never its total."""
    deadline = time.monotonic() + grace
    total, active = read_counts()
    while active and time.monotonic() < deadline:
        time.sleep(.02)
        total, active = read_counts()
    restart = is_recheck(flag)
    # Reopening uses only this worker and the app. No Node or other child is expected.
    valid_count = total == 2 if restart else total >= (3 if exit_code == 0 else 2)
    if active or not valid_count:
        mode = "recheck" if restart else "smoke"
        raise RuntimeError(f"Windows 作业进程未通过核对 mode={mode} total={total} active={active} exit={exit_code}")
    return total


def _windows(argv, cwd, env, timeout):
    """Assign a waiting worker to a fresh Windows Job before allowing the app to start."""
    from ctypes import wintypes as win

    class Accounting(ctypes.Structure):
        _fields_ = [("times", ctypes.c_int64 * 4), ("faults", win.DWORD),
                    ("total", win.DWORD), ("active", win.DWORD), ("terminated", win.DWORD)]

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)

    def api(name, result, *arguments):
        fn = getattr(kernel, name)
        fn.restype, fn.argtypes = result, arguments

        def call(*args):
            result = fn(*args)
            if not result:
                raise ctypes.WinError(ctypes.get_last_error())
            return result
        return call

    handle = win.HANDLE
    create = api("CreateJobObjectW", handle, win.LPVOID, win.LPCWSTR)
    assign = api("AssignProcessToJobObject", win.BOOL, handle, handle)
    open_process = api("OpenProcess", handle, win.DWORD, win.BOOL, win.DWORD)
    query = api("QueryInformationJobObject", win.BOOL, handle, ctypes.c_int, win.LPVOID,
                win.DWORD, win.LPVOID)
    terminate = api("TerminateJobObject", win.BOOL, handle, win.UINT)
    close = api("CloseHandle", win.BOOL, handle)
    job = create(None, None)
    worker = None
    try:
        worker = subprocess.Popen(
            [sys.executable, "-I", "-S", "-B", str(Path(__file__).resolve()), *argv],
            cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            creationflags=subprocess.CREATE_NO_WINDOW)
        proc = open_process(0x0100 | 0x0001, False, worker.pid)  # SET_QUOTA | TERMINATE
        try:
            assign(job, proc)
        finally:
            close(proc)
        output, _ = worker.communicate(b"start\n", timeout=timeout)
        if worker.returncode:
            raise RuntimeError("独立作业中的自检启动器失败")
        values = json.loads(output)
        def read_counts():
            count = Accounting()
            query(job, 1, ctypes.byref(count), ctypes.sizeof(count), None)  # BasicAccountingInformation
            return count.total, count.active
        total = job_count(read_counts, argv[-1], values["exit_code"])
        values.update(tree_empty=True, tracker="windows-job-object", processes=total)
        return values
    except BaseException:
        # The Job is unnamed and contains only the worker and descendants of this run.
        terminate(job, 1)
        if worker is not None and worker.poll() is None:
            worker.kill()
            worker.wait(timeout=10)
        raise
    finally:
        close(job)


if __name__ == "__main__":
    if (os.name != "nt" or len(sys.argv) != 3 or Path(sys.argv[1]).name != "enterprise-agent.exe"
            or (sys.argv[2] != "--trial-smoke" and not is_recheck(sys.argv[2]))
            or sys.stdin.buffer.readline() != b"start\n"):
        sys.exit(2)
    child = subprocess.Popen(sys.argv[1:], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=subprocess.PIPE, creationflags=subprocess.CREATE_NO_WINDOW)
    _, stderr = child.communicate()
    print(json.dumps({"pid": child.pid, "exit_code": child.returncode,
                      "stderr": stderr[:4096].decode("utf8", errors="replace")}))
