#!/usr/bin/env python3
"""CPU time of a process by thread over an interval (macOS): which periodic work costs what.

usage: tools/mac/threads.py <pid> <seconds> [label]
Reads every thread's user and system time (proc_pidinfo, PROC_PIDTHREADINFO) once a second and
prints, per thread name, the CPU used as % of one core and ms a second, busiest first. Clawdy
names its threads (`clawdy-procs`, `clawdy-hooks`, ...); the first thread is the main one. A
thread that starts and ends inside one second (a hook client, a file pass) may be missed: the
last line says how much of the process's own total the threads seen account for.
"""
import ctypes
import sys
import time

lib = ctypes.CDLL("/usr/lib/libproc.dylib")
# the third argument is 64 bits wide (a thread's id): without this it would be cut to 32
lib.proc_pidinfo.argtypes = [
    ctypes.c_int, ctypes.c_int, ctypes.c_uint64, ctypes.c_void_p, ctypes.c_int,
]
PROC_PIDLISTTHREADS, PROC_PIDTHREADINFO, PROC_PIDTASKINFO = 6, 5, 4


class ThreadInfo(ctypes.Structure):
    _fields_ = [
        ("user", ctypes.c_uint64), ("system", ctypes.c_uint64), ("cpu_usage", ctypes.c_int32),
        ("policy", ctypes.c_int32), ("run_state", ctypes.c_int32), ("flags", ctypes.c_int32),
        ("sleep_time", ctypes.c_int32), ("curpri", ctypes.c_int32), ("priority", ctypes.c_int32),
        ("maxpriority", ctypes.c_int32), ("name", ctypes.c_char * 64),
    ]


class TaskInfo(ctypes.Structure):
    _fields_ = [
        ("virtual_size", ctypes.c_uint64), ("resident_size", ctypes.c_uint64),
        ("total_user", ctypes.c_uint64), ("total_system", ctypes.c_uint64),
        ("threads_user", ctypes.c_uint64), ("threads_system", ctypes.c_uint64),
        ("policy", ctypes.c_int32), ("faults", ctypes.c_int32), ("pageins", ctypes.c_int32),
        ("cow_faults", ctypes.c_int32), ("messages_sent", ctypes.c_int32),
        ("messages_received", ctypes.c_int32), ("syscalls_mach", ctypes.c_int32),
        ("syscalls_unix", ctypes.c_int32), ("csw", ctypes.c_int32), ("threadnum", ctypes.c_int32),
        ("numrunning", ctypes.c_int32), ("priority", ctypes.c_int32),
    ]


class TimeBase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


tb = TimeBase()
ctypes.CDLL("/usr/lib/libSystem.B.dylib").mach_timebase_info(ctypes.byref(tb))


def threads(pid):
    """{thread id: (name, ns of CPU)}; the first thread listed is the main one."""
    ids = (ctypes.c_uint64 * 512)()
    n = lib.proc_pidinfo(pid, PROC_PIDLISTTHREADS, 0, ids, ctypes.sizeof(ids))
    if n <= 0:
        raise SystemExit(f"no threads read for {pid} (is it running, and yours?)")
    out = {}
    for i in range(n // 8):
        info = ThreadInfo()
        size = ctypes.sizeof(info)
        if lib.proc_pidinfo(pid, PROC_PIDTHREADINFO, ids[i], ctypes.byref(info), size) != size:
            continue  # it ended meanwhile
        name = info.name.decode("utf-8", "replace") or ("main" if i == 0 else "(unnamed)")
        out[ids[i]] = (name, info.user + info.system)
    return out


def total(pid):
    """ns of CPU of the whole process, ended threads included."""
    info = TaskInfo()
    size = ctypes.sizeof(info)
    if lib.proc_pidinfo(pid, PROC_PIDTASKINFO, 0, ctypes.byref(info), size) != size:
        return 0
    return (info.total_user + info.total_system) * tb.numer // tb.denom


def main():
    pid, secs = int(sys.argv[1]), float(sys.argv[2])
    label = sys.argv[3] if len(sys.argv) > 3 else f"pid {pid}"
    first = threads(pid)
    last = dict(first)
    start, t0 = total(pid), time.monotonic()
    while time.monotonic() - t0 < secs:
        time.sleep(min(1.0, max(0.0, secs - (time.monotonic() - t0))))
        last.update(threads(pid))
    took = time.monotonic() - t0
    by_name = {}
    for tid, (name, ns) in last.items():
        # a thread started since: all its time is of this interval
        used = ns - first.get(tid, (name, 0))[1]
        by_name[name] = by_name.get(name, 0) + used
    whole = total(pid) - start
    print(f"{label}: {whole / took / 1e7:.3f} % of a core over {took:.0f} s, by thread:")
    for name, ns in sorted(by_name.items(), key=lambda x: -x[1]):
        if ns:
            print(f"  {name:<24} {ns / took / 1e7:6.3f} %  {ns / took / 1e6:6.2f} ms/s")
    seen = sum(by_name.values())
    if whole:
        print(f"  (threads seen: {100 * seen / whole:.0f} % of the total)")


if __name__ == "__main__":
    main()
