<#
Run formatting, lint, tests, and build of the portable Windows acceptance ZIP.
This script never starts the window manager or uploads anything.
#>
[CmdletBinding()]
param([string]$OutputDirectory)

$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'Run this script on Windows with the x64 Rust MSVC toolchain.'
}
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
if (!$OutputDirectory) { $OutputDirectory = Join-Path $repo 'target\acceptance' }
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$fileName = 'Okna-0.1.0-alpha.3-test-win64.zip'
$final = Join-Path $output $fileName
if (Test-Path -LiteralPath $final) { throw "Output already exists: $final" }
$root = Join-Path ([IO.Path]::GetTempPath()) ("Okna acceptance " + [guid]::NewGuid().ToString('N'))
$stage = Join-Path $root 'package'
# Use code points so the script also parses in Windows PowerShell 5.1.
$cyrillic = -join (0x41E, 0x43A, 0x43D, 0x430 | ForEach-Object { [char]$_ })
$smoke = Join-Path $root "$cyrillic portable check"
$zip = Join-Path $root $fileName
$destTemp = $null

function Invoke-Cargo([string[]]$Arguments) {
    & cargo @Arguments
    if ($LASTEXITCODE -ne 0) { throw "cargo $($Arguments -join ' ') failed ($LASTEXITCODE)" }
}

Push-Location -LiteralPath $repo
try {
    Invoke-Cargo @('fmt', '--all', '--check')
    Invoke-Cargo @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings')
    Invoke-Cargo @('test', '--workspace', '--locked')
    $target = 'x86_64-pc-windows-msvc'
    $buildDir = Join-Path $repo 'target'
    Invoke-Cargo @('build', '--release', '--locked', '-p', 'okna', '-p', 'okna-settings', '--target', $target, '--target-dir', $buildDir)
    $editor = Join-Path $buildDir "$target\release\okna-settings.exe"
    if (!(Test-Path -LiteralPath $editor -PathType Leaf) -or (Get-Item -LiteralPath $editor).Length -le 0) {
        throw "Missing settings editor: $editor"
    }
    $exe = Join-Path $buildDir "$target\release\okna.exe"
    if (!(Test-Path -LiteralPath $exe -PathType Leaf) -or (Get-Item -LiteralPath $exe).Length -le 0) {
        throw "Missing executable: $exe"
    }

    New-Item -ItemType Directory -Path $stage, $smoke | Out-Null
    $files = @('okna.portable', 'README.md', 'FIRST_RUN_RU.md', 'TESTING.md', 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'UPSTREAM.md')
    foreach ($file in $files) { Copy-Item -LiteralPath (Join-Path $repo $file) -Destination $stage }
    Copy-Item -LiteralPath $exe, $editor -Destination $stage
    $marker = Join-Path $stage 'okna.portable'
    if ((Get-Item -LiteralPath $marker).Length -ne 0) { throw 'Invalid portable marker' }

    # Both settings modes get isolated profiles; don't touch the runner's profile
    # or any real Astur data. Start only the non-managing diagnostic command.
    $profile = Join-Path $root 'profile'
    $appdata = Join-Path $profile 'Roaming'
    $localdata = Join-Path $profile 'Local'
    $astur = Join-Path $appdata 'Astur'
    New-Item -ItemType Directory -Path $localdata, $astur -Force | Out-Null
    $sentinel = Join-Path $astur 'astur.conf'
    [IO.File]::WriteAllText($sentinel, "# keep Astur separate")
    $before = (Get-FileHash -LiteralPath $sentinel -Algorithm SHA256).Hash

    function Invoke-PortableProbe([string]$Path, [string]$DataPath) {
        $start = New-Object System.Diagnostics.ProcessStartInfo
        $start.FileName = Join-Path $Path 'okna.exe'
        $start.WorkingDirectory = $Path
        $start.Arguments = '--check'
        $start.UseShellExecute = $false
        $start.EnvironmentVariables['APPDATA'] = $appdata
        $start.EnvironmentVariables['LOCALAPPDATA'] = $localdata
        $start.EnvironmentVariables['USERPROFILE'] = $profile
        $process = [Diagnostics.Process]::Start($start)
        try {
            if (!$process.WaitForExit(30000)) { $process.Kill(); throw 'Okna --check timed out' }
            if ($process.ExitCode -ne 0) { throw "Okna --check failed ($($process.ExitCode))" }
        } finally { $process.Dispose() }
        foreach ($file in @('okna.conf', 'okna-check.txt')) {
            if (!(Test-Path -LiteralPath (Join-Path $DataPath $file) -PathType Leaf)) {
                throw "Okna --check did not create $file at the expected path"
            }
        }
    }

    Copy-Item -LiteralPath $exe, $marker -Destination $smoke
    $portableData = Join-Path $smoke 'data'
    Invoke-PortableProbe $smoke $portableData
    if (Test-Path -LiteralPath (Join-Path $appdata 'Okna')) { throw 'Portable mode wrote to AppData' }
    $config = Join-Path $portableData 'okna.conf'
    [IO.File]::AppendAllText($config, "`r`n# relocated config sentinel`r`n")
    $configHash = (Get-FileHash -LiteralPath $config -Algorithm SHA256).Hash
    $moved = Join-Path $root "$cyrillic moved"
    Move-Item -LiteralPath $smoke -Destination $moved
    $movedData = Join-Path $moved 'data'
    Invoke-PortableProbe $moved $movedData
    if ((Get-FileHash -LiteralPath (Join-Path $movedData 'okna.conf') -Algorithm SHA256).Hash -ne $configHash) {
        throw 'Moving the portable folder changed its saved configuration'
    }
    if (Test-Path -LiteralPath $smoke) { throw 'Portable mode recreated the old folder' }

    $installed = Join-Path $root 'no portable marker'
    New-Item -ItemType Directory -Path $installed | Out-Null
    Copy-Item -LiteralPath $exe -Destination $installed
    Invoke-PortableProbe $installed (Join-Path $appdata 'Okna')
    if (Test-Path -LiteralPath (Join-Path $installed 'data')) { throw 'Normal mode wrote portable data' }
    if ((Get-FileHash -LiteralPath $sentinel -Algorithm SHA256).Hash -ne $before) { throw 'Astur profile changed' }
    Write-Output 'Windows config: portable relocation, profile isolation and Astur preservation passed.'

    & (Join-Path $PSScriptRoot 'smoke-settings.ps1') -Executable $exe -PresetControlId 2010 -SaveControlId 1

    $expected = @('okna.exe', 'okna-settings.exe') + $files
    $inputs = $expected | ForEach-Object { Join-Path $stage $_ }
    Compress-Archive -LiteralPath $inputs -DestinationPath $zip
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $opened = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $actual = @($opened.Entries | ForEach-Object FullName)
        if ($actual.Count -ne $expected.Count -or
            (Compare-Object ($expected | Sort-Object) ($actual | Sort-Object) -CaseSensitive)) {
            throw 'Unexpected package contents'
        }
    } finally { $opened.Dispose() }

    New-Item -ItemType Directory -Path $output -Force | Out-Null
    # Publish locally only after verification, without replacing an existing archive.
    $destTemp = Join-Path $output (".okna-" + [guid]::NewGuid().ToString('N') + ".tmp")
    Copy-Item -LiteralPath $zip -Destination $destTemp
    [IO.File]::Move($destTemp, $final)
    $destTemp = $null
    Get-FileHash -LiteralPath $exe, $editor, $final -Algorithm SHA256
} finally {
    Pop-Location
    if ($destTemp -and (Test-Path -LiteralPath $destTemp)) { Remove-Item -LiteralPath $destTemp -Force }
    if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
}
