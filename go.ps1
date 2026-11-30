[CmdletBinding()]
param(
    [string]$Module = "",
    [switch]$Check,
    [switch]$UseSolutions,
    [switch]$List,
    [switch]$OpenGuide
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$CargoBin = Join-Path $HOME ".cargo\bin"
if (Test-Path $CargoBin) {
    $env:Path = "$CargoBin;$env:Path"
}

if ($OpenGuide) {
    $GuideHtml = Join-Path $RepoRoot "docs\WORKSHOP.html"
    if (Test-Path $GuideHtml) {
        Start-Process $GuideHtml
        exit 0
    }
    Write-Error "Missing $GuideHtml"
    exit 1
}

if ($List) {
    & python (Join-Path $RepoRoot "scripts\eval_module.py") --list
    exit $LASTEXITCODE
}

if ($Check) {
    & python (Join-Path $RepoRoot "scripts\verify_all.py")
    exit $LASTEXITCODE
}

$Target = if ([string]::IsNullOrWhiteSpace($Module)) { "all" } else { $Module }
$ArgsList = @((Join-Path $RepoRoot "scripts\eval_module.py"), $Target)
if ($UseSolutions) {
    $ArgsList += "--use-solutions"
}
& python @ArgsList
exit $LASTEXITCODE
