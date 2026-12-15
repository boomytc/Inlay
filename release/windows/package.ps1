param(
    [ValidateSet('x86_64-pc-windows-msvc')][string]$Target = 'x86_64-pc-windows-msvc'
)
$ErrorActionPreference = 'Stop'
$platform = 'windows-x64'
$watchTarget = 'x86_64-unknown-linux-musl'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$version = (& node "$PSScriptRoot/../common/version.mjs").Trim()
if ($LASTEXITCODE -ne 0) { throw 'cannot read the VERSION file' }
$config = Get-Content "$env:RUNNER_TEMP/build-config.json" -Raw | ConvertFrom-Json
if ($config.version -ne $version) { throw 'build configuration does not match the VERSION file' }
$release = "$root/target/$Target/release"
$bundle = "$release/bundle"
$stage = "$bundle/stage"
$stem = "Inlay-$version-$platform"
New-Item -ItemType Directory -Force $stage | Out-Null
foreach ($name in @('inlay.exe', 'inlay-pty.exe', 'conpty.dll', 'OpenConsole.exe')) {
    if (-not (Test-Path "$release/$name")) { throw "missing $name" }
    Copy-Item "$release/$name" "$stage/$name" -Force
}
Copy-Item "$root/crates/inlay-app/assets/inlay.ico" $stage -Force
# WSL runs bin/inlay with sh, which rejects CRLF line endings however the source was checked out.
New-Item -ItemType Directory -Force "$stage/bin" | Out-Null
$launcher = [IO.File]::ReadAllText("$PSScriptRoot/inlay").Replace("`r`n", "`n")
[IO.File]::WriteAllText("$stage/bin/inlay", $launcher, (New-Object Text.UTF8Encoding $false))
Copy-Item "$PSScriptRoot/inlay.cmd" "$stage/bin/inlay.cmd" -Force
Copy-Item "$PSScriptRoot/path.ps1" $stage -Force
# Document icons for the file types, one per group of types (see installer.nsi).
New-Item -ItemType Directory -Force "$stage/icons" | Out-Null
Copy-Item "$PSScriptRoot/icons/*.ico" "$stage/icons" -Force
Copy-Item "$root/target/$watchTarget/release/inlay-watch" $stage -Force

New-Item -ItemType Directory -Force "$stage/nsis", "$bundle/nsis" | Out-Null
[IO.File]::WriteAllText("$stage/nsis/inlay-installation", "nsis`n")
$makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
if (-not (Test-Path $makensis)) { throw 'NSIS 3.11 is required' }
$numericVersion = (($config.numericVersion.Split('.') + @('0', '0', '0', '0'))[0..3] -join '.')
$nsis = "$bundle/nsis/$stem-setup.exe"
$nsisArgs = @('/V2', '/INPUTCHARSET', 'UTF8', "/DVERSION=$version", "/DVIVERSION=$numericVersion", "/DSOURCE=$stage", "/DOUT_FILE=$nsis")
if ($env:INLAY_COMPONENT_KEY_HEX) {
    & node "$PSScriptRoot/../common/components.mjs" sign $Target "$stage/inlay-pty.exe" "$stage/inlay-pty.sig"
    if ($LASTEXITCODE -ne 0) { throw 'terminal helper signing failed' }
    $nsisArgs += "/DSIGNED_COMPONENTS"
}
if ($env:WINDOWS_CERTIFICATE_THUMBPRINT) { $nsisArgs += "/DSIGN_SCRIPT=$PSScriptRoot/sign.ps1" }
& $makensis @nsisArgs "$root/release/windows/installer.nsi"
if ($LASTEXITCODE -ne 0) { throw "makensis failed with $LASTEXITCODE" }
& "$PSScriptRoot/sign.ps1" -Target $Target -FilePath @($nsis)
