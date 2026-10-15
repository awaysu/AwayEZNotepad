# Windows release: build -> sign exe -> installer (Inno Setup) -> sign installer -> portable zip
# -> SHA256 (last: signing changes the bytes). Output in dist\ (git-ignored).
#
#   powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1 [-NoSign] [-Thumbprint <sha1>]
#
# The certificate is chosen by thumbprint only (CN=Awaysu, CurrentUser\My).
param(
    [switch]$NoSign,
    [string]$Thumbprint = "997D278FE3FD6FFA1F8E43683047530DE7210C66",
    [string]$TimestampServer = "http://timestamp.digicert.com"
)
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$cargo = Get-Content -Raw -Encoding UTF8 (Join-Path $Root "Cargo.toml")
if ($cargo -notmatch '(?ms)\[package\].*?^version\s*=\s*"([^"]+)"') { throw "No version in Cargo.toml" }
$Version = $Matches[1]
$nums = ($Version -replace '[-+].*$', '').Split('.') + @('0', '0', '0', '0')
$FileVersion = ($nums[0..3] -join '.')
Write-Host "==> AwayEZNotepad $Version (file version $FileVersion)"

$Dist = Join-Path $Root "dist"
$Name = "AwayEZNotepad-v$Version-windows-x64"
$Stage = Join-Path $Dist $Name
New-Item -ItemType Directory -Force $Dist | Out-Null
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force $Stage | Out-Null

Write-Host "==> 1/6  cargo build --release"
& cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
$Exe = Join-Path $Root "target\release\AwayEZNotepad.exe"

$cert = $null
if (-not $NoSign) {
    $cert = Get-Item "Cert:\CurrentUser\My\$Thumbprint" -ErrorAction SilentlyContinue
    if (-not $cert) { throw "Certificate $Thumbprint not found in CurrentUser\My (use -NoSign for an unsigned build)" }
}
function Sign-File([string]$Path) {
    if ($NoSign) { Write-Host "    (unsigned) $Path"; return }
    # A freshly copied exe is often still open in the virus scanner: retry a few times.
    for ($i = 1; $i -le 10; $i++) {
        $r = Set-AuthenticodeSignature -FilePath $Path -Certificate $cert -HashAlgorithm SHA256 -TimestampServer $TimestampServer
        $s = Get-AuthenticodeSignature -FilePath $Path
        if ($s.SignatureType -eq "Authenticode" -and $s.TimeStamperCertificate) { break }
        Write-Host "    retry $i ($($r.StatusMessage))"
        Start-Sleep -Seconds 3
    }
    if ($s.SignatureType -ne "Authenticode" -or -not $s.SignerCertificate -or -not $s.TimeStamperCertificate) {
        throw "Signing $Path failed: $($r.Status) $($r.StatusMessage)"
    }
    Write-Host "    signed $([IO.Path]::GetFileName($Path)) ($($s.Status))"
}

Write-Host "==> 2/6  sign exe + stage"
Copy-Item $Exe $Stage
Sign-File (Join-Path $Stage "AwayEZNotepad.exe")
Copy-Item (Join-Path $Root "README.md") $Stage
Copy-Item (Join-Path $Root "CHANGELOG.md") $Stage
Copy-Item (Join-Path $Root "assets\fonts\OFL-NotoEmoji.txt") $Stage

Write-Host "==> 3/6  Inno Setup"
$iscc = Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"
if (-not (Test-Path $iscc)) { $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" }
if (-not (Test-Path $iscc)) { throw "ISCC.exe (Inno Setup 6) not found" }
& $iscc /Q "/DMyAppVersion=$Version" "/DMyFileVersion=$FileVersion" "/DSourceDir=$Stage" "/DOutputDir=$Dist" (Join-Path $Root "installer\AwayEZNotepad.iss")
if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }
$Setup = Join-Path $Dist "AwayEZNotepad-Setup-v$Version.exe"

Write-Host "==> 4/6  sign installer"
Sign-File $Setup

Write-Host "==> 5/6  portable zip"
$Zip = Join-Path $Dist "$Name.zip"
if (Test-Path $Zip) { Remove-Item -Force $Zip }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($Stage, $Zip, [IO.Compression.CompressionLevel]::Optimal, $true)

Write-Host "==> 6/6  SHA256SUMS-windows.txt"
$sums = foreach ($f in @($Setup, $Zip)) {
    $h = (Get-FileHash -Algorithm SHA256 $f).Hash.ToLower()
    "$h  $([IO.Path]::GetFileName($f))"
}
[IO.File]::WriteAllLines((Join-Path $Dist "SHA256SUMS-windows.txt"), $sums)
$sums | ForEach-Object { Write-Host "    $_" }
Write-Host "==> Done"
