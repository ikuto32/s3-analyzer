// Below normal priority for this process and everything it starts, for good.
//
// Lowering the priority of the process is not enough on its own: a child inherits it, but Edge and
// Chrome set their own processes' priorities (a page's renderer back to normal, the GPU process
// above normal), so a check's browsers would compete with the player's own analysis on the same
// PC. On Windows the process is therefore put into a job object whose priority class is below
// normal: every process started from it afterwards is in the job, and no process in a job can
// raise itself above the job's class. (The job is made by a short PowerShell call; it lasts while
// any process is in it.) Elsewhere only the process' own priority is lowered.
import { spawnSync } from "node:child_process";
import os from "node:os";

const JOB = `
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class S3LowJob {
  [StructLayout(LayoutKind.Sequential)]
  public struct Basic {
    public long PerProcessUserTimeLimit; public long PerJobUserTimeLimit; public uint LimitFlags;
    public UIntPtr MinimumWorkingSetSize; public UIntPtr MaximumWorkingSetSize; public uint ActiveProcessLimit;
    public UIntPtr Affinity; public uint PriorityClass; public uint SchedulingClass;
  }
  [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr CreateJobObject(IntPtr attributes, string name);
  [DllImport("kernel32.dll", SetLastError = true)] public static extern bool SetInformationJobObject(IntPtr job, int infoClass, ref Basic info, uint length);
  [DllImport("kernel32.dll", SetLastError = true)] public static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
  [DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  public static string Lower(int pid) {
    IntPtr job = CreateJobObject(IntPtr.Zero, null);
    if (job == IntPtr.Zero) return "CreateJobObject " + Marshal.GetLastWin32Error();
    Basic b = new Basic();
    b.LimitFlags = 0x20;          // JOB_OBJECT_LIMIT_PRIORITY_CLASS
    b.PriorityClass = 0x4000;     // BELOW_NORMAL_PRIORITY_CLASS
    if (!SetInformationJobObject(job, 2, ref b, (uint)Marshal.SizeOf(typeof(Basic)))) return "SetInformationJobObject " + Marshal.GetLastWin32Error();
    IntPtr p = OpenProcess(0x0001 | 0x0100 | 0x0400 | 0x0200, false, pid);   // terminate, set quota, query, set information
    if (p == IntPtr.Zero) return "OpenProcess " + Marshal.GetLastWin32Error();
    if (!AssignProcessToJobObject(job, p)) return "AssignProcessToJobObject " + Marshal.GetLastWin32Error();
    return "ok";
  }
}
'@
[S3LowJob]::Lower(PID)
`;

/// Lower this process and all it starts from now on. Returns how ("job", "process" or "no").
/// With S3_PRIORITY=normal in the environment nothing is lowered: for when other work holds every
/// core at normal priority and a check below it would not get to run at all.
export function lowPriority() {
  if (process.env.S3_PRIORITY === "normal") return "no";
  try { os.setPriority(0, os.constants.priority.PRIORITY_BELOW_NORMAL); } catch (e) { return "no"; }
  if (process.platform !== "win32") return "process";
  const r = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", JOB.replace("PID", String(process.pid))], { encoding: "utf8", windowsHide: true, timeout: 30000 });
  return r.status === 0 && /^ok\s*$/m.test(r.stdout) ? "job" : "process";
}
