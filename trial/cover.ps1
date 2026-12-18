param([ValidateRange(5,120)][int]$Seconds=45)
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class CoverWin {
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowEx(uint ex,string type,string name,uint style,int x,int y,int w,int h,IntPtr parent,IntPtr menu,IntPtr module,IntPtr data);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h,int cmd);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool PeekMessage(out Message m,IntPtr h,uint min,uint max,uint mode);
    [DllImport("user32.dll")] static extern bool TranslateMessage(ref Message m);
    [DllImport("user32.dll")] static extern IntPtr DispatchMessage(ref Message m);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] static extern short GetAsyncKeyState(int key);
    [StructLayout(LayoutKind.Sequential)] struct Message { public IntPtr h; public uint id; public UIntPtr wp; public IntPtr lp; public uint time; public int x,y; public uint p; }
    public static void Run(int seconds) {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
        var width=GetSystemMetrics(0); var height=GetSystemMetrics(1);
        var h=CreateWindowEx(0x40008,"STATIC","Wallpaper trial cover (Escape closes)",0x80000001,0,0,width,height,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero);
        if(h==IntPtr.Zero) throw new InvalidOperationException("Cannot create native cover");
        ShowWindow(h,5);
        SetForegroundWindow(h);
        var end=DateTime.UtcNow.AddSeconds(seconds);
        while(IsWindow(h) && DateTime.UtcNow < end && GetAsyncKeyState(27)>=0) {
            Message msg;
            while(PeekMessage(out msg,IntPtr.Zero,0,0,1)) {
                TranslateMessage(ref msg);
                DispatchMessage(ref msg);
            }
            Thread.Sleep(25);
        }
        DestroyWindow(h);
    }
}
'@
[CoverWin]::Run($Seconds)
