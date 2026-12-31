// SPDX-License-Identifier: LGPL-2.1-or-later
// InputCaps from .NET with P/Invoke (no binding package; bundle libinputcaps.so.1, or
// inputcaps.dll on Windows, with the app).
// Output is identical to examples/c. On the live system (no argument) it also watches for
// INC_EXAMPLE_WATCH_S seconds in thread mode: the callback runs on the library's event thread.
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

static class Native
{
    const string Lib = "inputcaps";

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    public delegate void WatchCallback(IntPtr user, IntPtr snapshot, IntPtr diffJson);

    [DllImport(Lib)] public static extern uint inc_abi_version();
    [DllImport(Lib)] public static extern IntPtr inc_schema_version();
    [DllImport(Lib)] public static extern IntPtr inc_version();
    [DllImport(Lib)] public static extern IntPtr inc_last_error();
    [DllImport(Lib)] public static extern void inc_string_free(IntPtr s);
    [DllImport(Lib)] public static extern IntPtr inc_context_new();
    [DllImport(Lib)] public static extern IntPtr inc_context_new_fixture(byte[] dir);
    [DllImport(Lib)] public static extern void inc_context_free(IntPtr ctx);
    [DllImport(Lib)] public static extern IntPtr inc_probe(IntPtr ctx, byte[] scope, byte[] options);
    [DllImport(Lib)] public static extern void inc_snapshot_free(IntPtr snap);
    [DllImport(Lib)] public static extern ulong inc_snapshot_generation(IntPtr snap);
    [DllImport(Lib)] public static extern UIntPtr inc_snapshot_device_count(IntPtr snap);
    [DllImport(Lib)] public static extern IntPtr inc_snapshot_device_id(IntPtr snap, UIntPtr index);
    [DllImport(Lib)] public static extern IntPtr inc_snapshot_device_json(IntPtr snap, IntPtr id);
    [DllImport(Lib)] public static extern IntPtr inc_snapshot_findings_json(IntPtr snap);
    [DllImport(Lib)] public static extern IntPtr inc_snapshot_report_json(IntPtr snap, UIntPtr maxBytes);
    [DllImport(Lib)] public static extern IntPtr inc_watch_new(IntPtr ctx, byte[] scope, byte[] options, uint mode, WatchCallback cb, IntPtr user);
    [DllImport(Lib)] public static extern void inc_watch_free(IntPtr w);

    public const uint INC_WATCH_THREAD = 1;

    public static byte[] Utf8(string s) => s == null ? null : Encoding.UTF8.GetBytes(s + "\0");

    /// Byte length of a NUL-terminated UTF-8 string (what C's strlen counts).
    public static int Len(IntPtr p)
    {
        int n = 0;
        while (Marshal.ReadByte(p, n) != 0) n++;
        return n;
    }

    public static string Str(IntPtr p)
    {
        if (p == IntPtr.Zero) return null;
        int n = Len(p);
        var b = new byte[n];
        Marshal.Copy(p, b, 0, n);
        return Encoding.UTF8.GetString(b);
    }

    /// Copies an owned string and frees it (null for NULL).
    public static string Take(IntPtr p)
    {
        if (p == IntPtr.Zero) return null;
        try { return Str(p); } finally { inc_string_free(p); }
    }

    public static IntPtr Check(IntPtr h, string what)
    {
        if (h == IntPtr.Zero) throw new Exception(what + ": " + Str(inc_last_error()));
        return h;
    }
}

static class Program
{
    static int Bytes(string s) => Encoding.UTF8.GetByteCount(s);

    static int Main(string[] args)
    {
        var options = Native.Utf8("{\"deadline_ms\":0}");
        Console.Out.Write($"abi {Native.inc_abi_version()}\nversion {Native.Str(Native.inc_version())}\nschema {Native.Str(Native.inc_schema_version())}\n");
        bool live = args.Length == 0;
        var ctx = Native.Check(live ? Native.inc_context_new() : Native.inc_context_new_fixture(Native.Utf8(args[0])), "context");
        var snap = Native.Check(Native.inc_probe(ctx, null, options), "probe");
        ulong n = (ulong)Native.inc_snapshot_device_count(snap);
        Console.Out.Write($"generation {Native.inc_snapshot_generation(snap)}\ndevices {n}\n");
        for (ulong i = 0; i < n; i++)
        {
            var id = Native.inc_snapshot_device_id(snap, (UIntPtr)i);
            var json = Native.Take(Native.inc_snapshot_device_json(snap, id));
            Console.Out.Write($"{Native.Str(id)} device_bytes {Bytes(json)}\n");
        }
        Console.Out.Write($"findings_bytes {Bytes(Native.Take(Native.inc_snapshot_findings_json(snap)))}\n");
        Console.Out.Write($"report_bytes {Bytes(Native.Take(Native.inc_snapshot_report_json(snap, UIntPtr.Zero)))}\n");
        var capped = Native.Take(Native.inc_snapshot_report_json(snap, (UIntPtr)4096));
        var state = capped == null ? "too-large" : capped.Contains("\"truncated\":true") ? "truncated" : "whole";
        Console.Out.Write($"report_4k {state}\n");
        Native.inc_snapshot_free(snap);

        if (live)
        {
            // Keep the delegate alive while the library holds it.
            Native.WatchCallback cb = (user, s, diff) =>
            {
                var initial = Native.Str(diff).Contains("\"from_generation\":0,") ? "yes" : "no";
                Console.Out.Write($"watch generation {Native.inc_snapshot_generation(s)} devices {(ulong)Native.inc_snapshot_device_count(s)} initial {initial}\n");
                Console.Out.Flush();
            };
            var w = Native.Check(Native.inc_watch_new(ctx, null, options, Native.INC_WATCH_THREAD, cb, IntPtr.Zero), "watch");
            int seconds = int.TryParse(Environment.GetEnvironmentVariable("INC_EXAMPLE_WATCH_S"), out var v) ? v : 0;
            Thread.Sleep(seconds * 1000);
            Native.inc_watch_free(w);
            GC.KeepAlive(cb);
        }
        Native.inc_context_free(ctx);
        return 0;
    }
}
