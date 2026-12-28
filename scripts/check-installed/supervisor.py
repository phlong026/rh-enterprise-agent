"""Track only the processes started by one installation check. Python standard library."""
import ctypes
import os
from pathlib import PureWindowsPath
import signal
import subprocess
import sys
import tempfile
import time


def is_recheck(arg, prefix="--trial-recheck="):
    suffix = arg[len(prefix):]
    return (arg.startswith(prefix) and 1 <= len(suffix) <= 10 and suffix.isascii() and
            suffix.isdecimal() and suffix[0] != "0" and int(suffix) <= 0xffffffff)


def is_skill_check(arg):
    return arg == "--trial-skill-check" or is_recheck(arg, "--trial-skill-recheck=")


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


class JobCountError(RuntimeError):
    """Only include the known mode and numeric counts from our own Job Object."""


def job_count(read_counts, flag, exit_code, grace=2):
    """Allow the job's active count to settle after the program exits, never its total."""
    deadline = time.monotonic() + grace
    total, active = read_counts()
    while active and time.monotonic() < deadline:
        time.sleep(.02)
        total, active = read_counts()
    restart = is_recheck(flag)
    # The job starts at the suspended GUI program. Reopening and native skill checks have no child.
    valid_count = total == 1 if restart or is_skill_check(flag) else total >= (2 if exit_code == 0 else 1)
    if flag == "--trial-interruption":
        valid_count = total == 2
    if active or not valid_count:
        mode = "skill" if is_skill_check(flag) else ("recheck" if restart else "smoke")
        if flag == "--trial-interruption":
            mode = "interruption"
        raise JobCountError(f"Windows 作业进程未通过核对 mode={mode} total={total} active={active} exit={exit_code}")
    return total


def windows_command(argv):
    if (len(argv) != 2 or PureWindowsPath(argv[0]).name != "enterprise-agent.exe"
            or not PureWindowsPath(argv[0]).is_absolute()
            or (argv[1] not in ("--trial-smoke", "--trial-interruption")
                and not is_recheck(argv[1]) and not is_skill_check(argv[1]))):
        raise ValueError("验收命令不匹配")
    return subprocess.list2cmdline(argv)


def windows_block(env):
    if (len({k.upper() for k in env}) != len(env)
            or any(not k or "=" in k or "\0" in k + v for k, v in env.items())):
        raise ValueError("验收环境变量格式无效")
    return "".join(f"{k}={env[k]}\0" for k in sorted(env, key=str.upper)) + "\0"


def _windows(argv, cwd, env, timeout):
    """Attach the suspended app itself. Python launchers and their console hosts stay outside."""
    from ctypes import wintypes as win

    class Startup(ctypes.Structure):
        _fields_ = [("size", win.DWORD), ("reserved", win.LPWSTR), ("desktop", win.LPWSTR),
                    ("title", win.LPWSTR), ("layout", win.DWORD * 7), ("flags", win.DWORD),
                    ("show", win.WORD), ("reserved_size", win.WORD), ("reserved2", win.LPVOID),
                    ("stdio", win.HANDLE * 3)]

    class Process(ctypes.Structure):
        _fields_ = [("process", win.HANDLE), ("thread", win.HANDLE),
                    ("pid", win.DWORD), ("tid", win.DWORD)]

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
    start = api("CreateProcessW", win.BOOL, win.LPCWSTR, win.LPWSTR, win.LPVOID, win.LPVOID,
                win.BOOL, win.DWORD, win.LPVOID, win.LPCWSTR, ctypes.POINTER(Startup),
                ctypes.POINTER(Process))
    stop = api("TerminateProcess", win.BOOL, handle, win.UINT)
    get_exit = api("GetExitCodeProcess", win.BOOL, handle, ctypes.POINTER(win.DWORD))
    kernel.ResumeThread.argtypes, kernel.ResumeThread.restype = [handle], win.DWORD
    kernel.WaitForSingleObject.argtypes, kernel.WaitForSingleObject.restype = [handle, win.DWORD], win.DWORD
    query = api("QueryInformationJobObject", win.BOOL, handle, ctypes.c_int, win.LPVOID,
                win.DWORD, win.LPVOID)
    terminate = api("TerminateJobObject", win.BOOL, handle, win.UINT)
    close = api("CloseHandle", win.BOOL, handle)
    command = ctypes.create_unicode_buffer(windows_command(argv))
    environment = ctypes.create_unicode_buffer(windows_block(env))
    startup, proc = Startup(), Process()
    startup.size = ctypes.sizeof(startup)
    job = create(None, None)
    assigned = False
    try:
        # CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT. Use the GUI subsystem, no inherited handles.
        start(argv[0], command, None, None, False, 0x00000004 | 0x00000400,
              environment, str(cwd), ctypes.byref(startup), ctypes.byref(proc))
        assign(job, proc.process)
        assigned = True
        if kernel.ResumeThread(proc.thread) != 1:
            raise OSError("验收进程未从挂起状态启动")
        waited = kernel.WaitForSingleObject(proc.process, int(timeout * 1000))
        if waited == 258:
            raise TimeoutError("安装自检超时")
        if waited != 0:
            raise ctypes.WinError(ctypes.get_last_error())
        code = win.DWORD()
        get_exit(proc.process, ctypes.byref(code))

        def read_counts():
            count = Accounting()
            query(job, 1, ctypes.byref(count), ctypes.sizeof(count), None)
            return count.total, count.active
        total = job_count(read_counts, argv[-1], code.value)
        return {"pid": proc.pid, "exit_code": code.value, "stderr": "", "tree_empty": True,
                "tracker": "windows-job-object", "processes": total}
    except BaseException:
        if assigned:
            terminate(job, 1)
        elif proc.process:
            stop(proc.process, 1)
        if proc.process:
            kernel.WaitForSingleObject(proc.process, 10000)
        raise
    finally:
        for owned in (proc.thread, proc.process, job):
            if owned:
                close(owned)
