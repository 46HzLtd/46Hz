using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Hz46.Mgr.Core.Trial;
using Microsoft.Win32.SafeHandles;

namespace Hz46.Mgr.Services;

/// <summary>
/// The trial run's ties to the manager: a job object with <c>JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE</c> (the manager holds
/// its only handle, so when the manager exits or crashes Windows ends every process in it), and Ctrl+C delivered to the
/// child's hidden console so the server shuts down cleanly (it drains its connections) before it is ended.
/// </summary>
public sealed class WindowsProcessContainment : IProcessContainment, IDisposable
{
    private const uint JobObjectLimitKillOnJobClose = 0x00002000;
    private const int JobObjectExtendedLimitInformation = 9;
    private const uint CtrlCEvent = 0;
    private const uint CtrlBreakEvent = 1;

    /// <summary>AttachConsole is per process: one interrupt at a time.</summary>
    private static readonly object ConsoleGate = new();

    /// <summary>
    /// The manager's own Ctrl+C handler: it swallows Ctrl+C and Ctrl+Break (a window app never needs them). A handler,
    /// not SetConsoleCtrlHandler(NULL, TRUE): that flag would be inherited by the next trial process, which would then
    /// ignore the Ctrl+C meant for it. Kept in a static field so the delegate outlives every call into Windows.
    /// </summary>
    private static readonly ConsoleCtrlHandler SwallowInterrupts = ctrlType => ctrlType is CtrlCEvent or CtrlBreakEvent;

    private static bool _handlerInstalled;

    private readonly object _gate = new();
    private SafeJobHandle? _job;

    public void Contain(Process process)
    {
        ArgumentNullException.ThrowIfNull(process);
        lock (_gate)
        {
            _job ??= CreateKillOnCloseJob();
            if (!AssignProcessToJobObject(_job, process.Handle))
            {
                throw new Win32Exception(Marshal.GetLastWin32Error(), "the trial process could not be tied to the manager (job object)");
            }
        }
    }

    public bool RequestInterrupt(int processId)
    {
        lock (ConsoleGate)
        {
            // The event reaches every process on the console, the manager included for a moment: its handler swallows
            // it (installed once and kept, so a late delivery cannot end the manager either).
            if (!_handlerInstalled)
            {
                _handlerInstalled = SetConsoleCtrlHandler(SwallowInterrupts, true);
            }
            // A GUI process has no console of its own: borrow the child's, send Ctrl+C to it and let it go again.
            if (!_handlerInstalled || !AttachConsole((uint)processId))
            {
                return false;
            }
            try
            {
                return GenerateConsoleCtrlEvent(CtrlCEvent, 0);
            }
            finally
            {
                FreeConsole();
            }
        }
    }

    public void Dispose()
    {
        lock (_gate)
        {
            // Closing the last handle ends whatever still runs in the job.
            _job?.Dispose();
            _job = null;
        }
    }

    private static SafeJobHandle CreateKillOnCloseJob()
    {
        var job = CreateJobObject(IntPtr.Zero, null);
        if (job.IsInvalid)
        {
            throw new Win32Exception(Marshal.GetLastWin32Error(), "a job object could not be created");
        }
        var info = new JobObjectExtendedLimitInformationData
        {
            BasicLimitInformation = new JobObjectBasicLimitInformation { LimitFlags = JobObjectLimitKillOnJobClose },
        };
        var size = Marshal.SizeOf<JobObjectExtendedLimitInformationData>();
        var buffer = Marshal.AllocHGlobal(size);
        try
        {
            Marshal.StructureToPtr(info, buffer, fDeleteOld: false);
            if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, buffer, (uint)size))
            {
                var error = Marshal.GetLastWin32Error();
                job.Dispose();
                throw new Win32Exception(error, "the job object could not be set to end its processes");
            }
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
        return job;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JobObjectBasicLimitInformation
    {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IoCounters
    {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JobObjectExtendedLimitInformationData
    {
        public JobObjectBasicLimitInformation BasicLimitInformation;
        public IoCounters IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    private sealed class SafeJobHandle : SafeHandleZeroOrMinusOneIsInvalid
    {
        public SafeJobHandle()
            : base(ownsHandle: true)
        {
        }

        protected override bool ReleaseHandle() => CloseHandle(handle);
    }

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern SafeJobHandle CreateJobObject(IntPtr jobAttributes, string? name);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetInformationJobObject(SafeJobHandle job, int infoClass, IntPtr info, uint length);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool AssignProcessToJobObject(SafeJobHandle job, IntPtr process);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseHandle(IntPtr handle);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool AttachConsole(uint processId);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool FreeConsole();

    [return: MarshalAs(UnmanagedType.Bool)]
    private delegate bool ConsoleCtrlHandler(uint ctrlType);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetConsoleCtrlHandler(ConsoleCtrlHandler handler, [MarshalAs(UnmanagedType.Bool)] bool add);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GenerateConsoleCtrlEvent(uint ctrlEvent, uint processGroupId);
}
