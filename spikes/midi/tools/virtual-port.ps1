# Creates a loopback MIDI port with teVirtualMIDI (installed with loopMIDI) that lives while this script runs:
# everything an application sends to the port's output is sent back to its input from the driver callback.
# Usage (Windows PowerShell): .\virtual-port.ps1 -Name MintStudioTest -Seconds 120
# WinMM shows the name up to the first space in some hosts; use a name without spaces for scripted runs.
param([string]$Name = "MintStudioTest", [int]$Seconds = 120)
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class TeVirtualMidi {
  [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
  public delegate void Callback(IntPtr port, IntPtr data, uint length, IntPtr instance);
  [DllImport("teVirtualMIDI64.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  public static extern IntPtr virtualMIDICreatePortEx2(string name, Callback callback, IntPtr instance, uint maxSysex, uint flags);
  [DllImport("teVirtualMIDI64.dll")]
  public static extern bool virtualMIDISendData(IntPtr port, IntPtr data, uint length);
  [DllImport("teVirtualMIDI64.dll")]
  public static extern void virtualMIDIClosePort(IntPtr port);
  public static IntPtr Port;
  public static Callback Echo = delegate(IntPtr port, IntPtr data, uint length, IntPtr instance) { virtualMIDISendData(Port, data, length); };
}
"@
# flags 0: raw bytes, both directions instantiated.
$port = [TeVirtualMidi]::virtualMIDICreatePortEx2($Name, [TeVirtualMidi]::Echo, [IntPtr]::Zero, 65535, 0)
if ($port -eq [IntPtr]::Zero) { throw "port creation failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
[TeVirtualMidi]::Port = $port
Write-Output "port '$Name' up for $Seconds s"
Start-Sleep -Seconds $Seconds
[TeVirtualMidi]::virtualMIDIClosePort($port)
