#!/usr/bin/env python3
"""Exact CPU time, wake-ups, energy and memory of a process over an interval (macOS).

usage: tools/mac/rusage.py <pid> <seconds> [label]
Reads proc_pid_rusage (RUSAGE_INFO_V4) before and after and prints one line: CPU as % of one
core and ms a second, idle and interrupt wake-ups a second, billed energy, instructions,
memory footprint. Checked against a busy loop: 99.9985 %.
"""
import ctypes
import sys
import time

lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")


class TB(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


tb = TB()
lib.mach_timebase_info(ctypes.byref(tb))

NAMES = [
    "user", "system", "pkg_idle_wkups", "interrupt_wkups", "pageins", "wired", "resident",
    "phys_footprint", "start", "exit", "c_user", "c_system", "c_pkg", "c_int", "c_pageins",
    "c_elapsed", "disk_read", "disk_written", "qos_default", "qos_maint", "qos_bg", "qos_util",
    "qos_legacy", "qos_ui", "qos_uint", "billed_sys", "serviced_sys", "logical_writes",
    "life_max_footprint", "instructions", "cycles", "billed_energy", "serviced_energy",
    "interval_max_footprint", "runnable",
]


class RU(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [(n, ctypes.c_uint64) for n in NAMES]


def read(pid):
    r = RU()
    if lib.proc_pid_rusage(pid, 4, ctypes.byref(r)) != 0:
        raise SystemExit(f"proc_pid_rusage failed for {pid}")
    return {n: getattr(r, n) for n in NAMES}


def ns(ticks):
    return ticks * tb.numer / tb.denom


def main():
    pid, secs = int(sys.argv[1]), float(sys.argv[2])
    label = sys.argv[3] if len(sys.argv) > 3 else ""
    a, t0 = read(pid), time.monotonic()
    time.sleep(secs)
    b, t1 = read(pid), time.monotonic()
    dt = t1 - t0
    cpu_ms = (ns(b["user"] - a["user"]) + ns(b["system"] - a["system"])) / 1e6
    wk = (b["pkg_idle_wkups"] - a["pkg_idle_wkups"]) / dt
    iw = (b["interrupt_wkups"] - a["interrupt_wkups"]) / dt
    energy_mw = (b["billed_energy"] - a["billed_energy"]) / 1e6 / dt  # nJ -> mJ/s = mW
    instr = (b["instructions"] - a["instructions"]) / dt / 1e6
    print(
        f"{label:<34} {dt:6.2f} s  cpu {cpu_ms / dt / 10:7.4f} %  ({cpu_ms / dt:7.3f} ms/s)  "
        f"idle wake-ups {wk:7.2f}/s  intr wake-ups {iw:7.2f}/s  energy {energy_mw:7.3f} mW  "
        f"instr {instr:8.3f} M/s  footprint {b['phys_footprint'] / 1048576:6.2f} MB"
    )


main()
