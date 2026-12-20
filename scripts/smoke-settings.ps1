<#
Exercise the real Okna settings process on a disposable portable profile.
The normal manager is not started. No shell-global input is injected.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][int]$PresetControlId,
    [Parameter(Mandatory)][int]$SaveControlId
)

$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'Run the settings smoke on Windows.'
}
$Executable = (Resolve-Path -LiteralPath $Executable).Path
if (-not ('OknaSettingsSmokeNative' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class OknaSettingsSmokeNative {
    private delegate bool WindowCallback(IntPtr hwnd, IntPtr data);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumWindows(WindowCallback callback, IntPtr data);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);

    [DllImport("user32.dll")]
    private static extern IntPtr GetDlgItem(IntPtr hwnd, int id);

    [DllImport("user32.dll", EntryPoint = "PostMessageW")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PostMessage(IntPtr hwnd, uint msg, UIntPtr wParam, IntPtr lParam);

    public static IntPtr FindSettings(uint pid, int preset, int save) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate (IntPtr hwnd, IntPtr unused) {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner == pid && GetDlgItem(hwnd, preset) != IntPtr.Zero &&
                GetDlgItem(hwnd, save) != IntPtr.Zero) {
                found = hwnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static bool Click(IntPtr settings, int id) {
        IntPtr button = GetDlgItem(settings, id);
        // WM_COMMAND / BN_CLICKED. Send to this process's own settings window.
        return button != IntPtr.Zero && PostMessage(settings, 0x0111, new UIntPtr((uint)id), button);
    }
}
'@
}

$root = Join-Path ([IO.Path]::GetTempPath()) ("Okna settings smoke " + [guid]::NewGuid().ToString('N'))
$portableExe = Join-Path $root 'okna.exe'
$configDir = Join-Path $root 'data'
$config = Join-Path $configDir 'okna.conf'
$process = $null
try {
    New-Item -ItemType Directory -Path $configDir -Force | Out-Null
    Copy-Item -LiteralPath $Executable -Destination $portableExe
    $null = New-Item -ItemType File -Path (Join-Path $root 'okna.portable')
    [IO.File]::WriteAllText($config, @'
# This comment belongs to the user.
workspace_mode = per_monitor
workspace_anchor = primary
workspaces = 4
start_tiled = true
cursor_follows_focus = true
status_bar = none
launcher_enabled = false
outer_gap = 17
'@)
    # Older builds treat unknown switches as a request to start managing
    # windows. Verify the settings capability using the safe --help command.
    $helpStart = New-Object System.Diagnostics.ProcessStartInfo
    $helpStart.FileName = $portableExe
    $helpStart.WorkingDirectory = $root
    $helpStart.Arguments = '--help'
    $helpStart.UseShellExecute = $false
    $helpStart.RedirectStandardOutput = $true
    $helpProcess = [Diagnostics.Process]::Start($helpStart)
    try {
        $helpOutput = $helpProcess.StandardOutput.ReadToEndAsync()
        if (!$helpProcess.WaitForExit(5000)) { $helpProcess.Kill(); throw 'Okna --help timed out' }
        if ($helpProcess.ExitCode -ne 0 -or $helpOutput.GetAwaiter().GetResult() -notmatch '(?m)^\s*--settings\s+') {
            throw 'The executable does not advertise --settings; not starting it'
        }
    } finally { $helpProcess.Dispose() }

    $process = Start-Process -FilePath $portableExe -ArgumentList '--settings' -WorkingDirectory $root -PassThru
    $wnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 100 -and $wnd -eq [IntPtr]::Zero; $i++) {
        if ($process.HasExited) { throw "Settings exited before opening ($($process.ExitCode))" }
        $wnd = [OknaSettingsSmokeNative]::FindSettings([uint32]$process.Id, $PresetControlId, $SaveControlId)
        if ($wnd -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 100 }
    }
    if ($wnd -eq [IntPtr]::Zero) { throw 'Windows settings controls were not found' }
    if (![OknaSettingsSmokeNative]::Click($wnd, $PresetControlId) -or
        ![OknaSettingsSmokeNative]::Click($wnd, $SaveControlId)) {
        throw 'Could not activate the first-run preset and save controls'
    }
    $expected = @(
        '(?m)^workspace_mode\s*=\s*shared\s*$',
        '(?m)^workspace_anchor\s*=\s*right\s*$',
        '(?m)^workspaces\s*=\s*8\s*$',
        '(?m)^workspace_keys\s*=\s*1 6 2 7 3 8 4 9\s*$',
        '(?m)^start_tiled\s*=\s*false\s*$',
        '(?m)^cursor_follows_focus\s*=\s*false\s*$',
        '(?m)^status_bar\s*=\s*legacy\s*$',
        '(?m)^launcher_enabled\s*=\s*true\s*$',
        '(?m)^outer_gap\s*=\s*17\s*$',
        '(?m)^# This comment belongs to the user\.\s*$'
    )
    if (!$process.WaitForExit(10000)) { throw 'Settings did not close after saving the preset' }
    if ($process.ExitCode -ne 0) { throw "Settings exited with $($process.ExitCode)" }
    $saved = [IO.File]::ReadAllText($config)
    $missing = @($expected | Where-Object { $saved -notmatch $_ })
    if ($missing.Count) { throw "Portable settings were not correctly saved: $($missing -join ', ')" }
    Write-Output 'Windows settings: GUI preset saved in the portable profile; unrelated settings survived.'
} finally {
    if ($process -and !$process.HasExited) { $process.Kill(); [void]$process.WaitForExit(5000) }
    if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
}
