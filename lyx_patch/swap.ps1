param(
    [Parameter(Mandatory)][ValidateSet('Install', 'Restore')][string] $Action,
    [string] $InstallRoot = $env:LYXDIR
)

$ErrorActionPreference = 'Stop'

function Get-PeMachine([string] $Path) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        $reader.BaseStream.Position = 0x3c
        $reader.BaseStream.Position = $reader.ReadInt32()
        if ($reader.ReadUInt32() -ne 0x4550) { throw "Invalid Windows executable at $Path." }
        return $reader.ReadUInt16()
    } finally {
        $reader.Dispose()
    }
}

try {
    if (!$InstallRoot) {
        $candidates = @(
            "$env:LOCALAPPDATA\Programs\LyX 2.5"
            "$env:ProgramFiles\LyX 2.5"
            "${env:ProgramFiles(x86)}\LyX 2.5"
        )
        $InstallRoot = $candidates | Where-Object {
            [IO.File]::Exists("$_\bin\LyX.exe") -or [IO.File]::Exists("$_\bin\LyX.exe.orig")
        } | Select-Object -First 1
    }
    if (!$InstallRoot) { throw 'Set LYXDIR to your LyX installation folder and run the script again.' }
    $bin = (Resolve-Path -LiteralPath (Join-Path $InstallRoot 'bin')).ProviderPath
    $target = Join-Path $bin 'LyX.exe'
    $backup = "$target.orig"
    $patch = Join-Path $PSScriptRoot 'runtime\LyX2.5.1.exe'
    $created = $false
    $lock = [Threading.Mutex]::new($false, 'Global\lq-LyX-patch', [ref]$created)
    try {
        if (!$created) { throw 'Another LyX patch operation is running. Wait for it to finish.' }
        if ($Action -eq 'Restore') {
            if (![IO.File]::Exists($backup)) { throw "No saved original at $backup." }
            if ([IO.File]::Exists($target)) {
                [IO.File]::Replace($backup, $target, [System.Management.Automation.Language.NullString]::Value)
            } else {
                [IO.File]::Move($backup, $target)
            }
            Write-Output "Restored the original LyX at $target."
            return
        }

        $patchHash = (Get-FileHash -LiteralPath $patch).Hash
        if ((Get-FileHash -LiteralPath $target).Hash -eq $patchHash) {
            Write-Output "The patched LyX is already installed at $target."
            return
        }
        if ([IO.File]::Exists($backup)) {
            throw "An earlier backup exists at $backup. Move it to a safe location before installing over this copy of LyX."
        }
        $qt = [Diagnostics.FileVersionInfo]::GetVersionInfo((Join-Path $bin 'Qt6Core.dll'))
        if ($qt.ProductVersion -notmatch '^6\.10\.2($|\.)' -or
            (Get-PeMachine $target) -ne (Get-PeMachine $patch)) {
            throw 'This patch requires x64 LyX and Qt 6.10.2. Check Help > About LyX.'
        }
        $staged = Join-Path $bin ([IO.Path]::GetRandomFileName())
        try {
            [IO.File]::Copy($patch, $staged)
            [IO.File]::Replace($staged, $target, $backup)
        } finally {
            if ([IO.File]::Exists($staged)) { [IO.File]::Delete($staged) }
        }
        Write-Output "Installed the patched LyX at $target. Your original is saved at $backup."
    } finally {
        $lock.Dispose()
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    if ($_.Exception.GetBaseException() -is [IO.IOException] -or
        $_.Exception.GetBaseException() -is [UnauthorizedAccessException]) {
        [Console]::Error.WriteLine('Check the files, close LyX, and check write access to its bin folder before retrying.')
    }
    exit 1
}
