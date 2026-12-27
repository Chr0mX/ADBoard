# Download ADB + scrcpy + the OCR models (macro text steps) into ./temp/,
# install into dist/windows/vendor/.
# Usage (PowerShell, from repo root):
#   .\scripts\fetch-deps.ps1
#   .\scripts\fetch-deps.ps1 -Force
#   .\scripts\fetch-deps.ps1 -Target all
#   .\scripts\fetch-deps.ps1 -PaddleOcr      # only the optional PaddleOCR models (31 MB)

[CmdletBinding()]
param(
    [ValidateSet("windows", "linux", "all")]
    [string]$Target = "windows",
    [switch]$Force,
    [switch]$PaddleOcr
)

$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TempDir = Join-Path $Root "temp"
$ScrcpyRepo = "Genymobile/scrcpy"

function Write-Step([string]$Message) { Write-Host "+ $Message" }

# Pinned versions (scripts\deps.versions) and the SHA-256 of each published file (scripts\deps.sha256).
$Pinned = @{}
foreach ($line in Get-Content (Join-Path $PSScriptRoot "deps.versions")) {
    if ($line -match '^\s*([A-Z_]+)=(\S+)') { $Pinned[$Matches[1]] = $Matches[2] }
}
$PlatformToolsVersion = if ($env:PLATFORM_TOOLS_VERSION) { $env:PLATFORM_TOOLS_VERSION } else { $Pinned["PLATFORM_TOOLS_PINNED"] }

# A downloaded file must match the sum recorded for its published name; one with no recorded sum is refused
# unless FETCH_ALLOW_UNVERIFIED=1 (the sum is printed so it can be checked and added to deps.sha256).
function Confirm-Download([string]$File, [string]$Asset) {
    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $File).Hash.ToLower()
    $want = $null
    foreach ($line in Get-Content (Join-Path $PSScriptRoot "deps.sha256")) {
        $parts = $line -split '\s+'
        if ($parts.Length -ge 2 -and $parts[1] -eq $Asset) { $want = $parts[0]; break }
    }
    if (-not $want) {
        if ($env:FETCH_ALLOW_UNVERIFIED -eq "1") {
            Write-Warning "no recorded checksum for $Asset (sha256 $got); continuing because FETCH_ALLOW_UNVERIFIED=1"
            return
        }
        Remove-Item -Force $File
        throw "no recorded checksum for $Asset in scripts\deps.sha256 (the download has sha256 $got). Check the release and add '$got  $Asset' there, or set FETCH_ALLOW_UNVERIFIED=1."
    }
    if ($got -ne $want) {
        Remove-Item -Force $File
        throw "checksum mismatch for ${Asset}: got $got, expected $want (download removed; run again)"
    }
    Write-Step "checksum ok: $Asset"
}

function Test-FileOk([string]$Path) {
    return (Test-Path -LiteralPath $Path -PathType Leaf) -and ((Get-Item -LiteralPath $Path).Length -gt 0)
}

function Get-Download([string]$Url, [string]$Dest) {
    $dir = Split-Path -Parent $Dest
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    if ((Test-FileOk $Dest) -and -not $Force) {
        Write-Step "cache hit: $Dest"
        return
    }
    Write-Step "download: $Url"
    $partial = "$Dest.partial"
    Invoke-WebRequest -Uri $Url -OutFile $partial
    Move-Item -Force $partial $Dest
}

function Expand-ArchiveClean([string]$Zip, [string]$Dest) {
    if (Test-Path $Dest) { Remove-Item -Recurse -Force $Dest }
    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    Expand-Archive -Path $Zip -DestinationPath $Dest -Force
}

function Get-LatestScrcpyTag {
    if ($env:SCRCPY_VERSION -eq "latest") {
        $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/$ScrcpyRepo/releases/latest"
        return $rel.tag_name
    }
    $v = if ($env:SCRCPY_VERSION) { $env:SCRCPY_VERSION.TrimStart("v") } else { $Pinned["SCRCPY_PINNED"] }
    return "v$v"
}

function Install-WindowsAdb {
    $destDir = Join-Path $Root "dist\windows\vendor\adb"
    $adb = Join-Path $destDir "adb.exe"
    if ((Test-FileOk $adb) -and -not $Force) {
        Write-Step "skip windows adb (present): $adb"
        return
    }
    $asset = "platform-tools_r$PlatformToolsVersion-win.zip"
    $zip = Join-Path $TempDir "downloads\$asset"
    $extract = Join-Path $TempDir "extract\platform-tools-windows"
    Get-Download "https://dl.google.com/android/repository/$asset" $zip
    Confirm-Download $zip $asset
    Expand-ArchiveClean $zip $extract
    New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    Copy-Item -Force (Join-Path $extract "platform-tools\adb.exe") $adb
    foreach ($f in @("AdbWinApi.dll", "AdbWinUsbApi.dll")) {
        $src = Join-Path $extract "platform-tools\$f"
        if (Test-Path $src) { Copy-Item -Force $src (Join-Path $destDir $f) }
    }
    Write-Step "installed windows adb → $adb"
}

function Install-WindowsScrcpy {
    $destDir = Join-Path $Root "dist\windows\vendor\scrcpy"
    $bin = Join-Path $destDir "scrcpy.exe"
    $tag = Get-LatestScrcpyTag
    $ver = $tag.TrimStart("v")
    $versionFile = Join-Path $destDir ".version"
    if ((Test-FileOk $bin) -and (Test-Path $versionFile) -and ((Get-Content $versionFile -Raw).Trim() -eq $ver) -and -not $Force) {
        Write-Step "skip windows scrcpy (present $ver): $bin"
        return
    }
    $asset = "scrcpy-win64-$tag.zip"
    $zip = Join-Path $TempDir "downloads\$asset"
    $extract = Join-Path $TempDir "extract\scrcpy-win64-$ver"
    Get-Download "https://github.com/$ScrcpyRepo/releases/download/$tag/$asset" $zip
    Confirm-Download $zip $asset
    Expand-ArchiveClean $zip $extract
    $nested = Get-ChildItem -Directory $extract | Where-Object { $_.Name -like "scrcpy-win64-*" } | Select-Object -First 1
    if (-not $nested) { throw "scrcpy windows archive layout unexpected under $extract" }
    New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    Get-ChildItem -Force $destDir | Where-Object { $_.Name -notin @("README.md", ".gitkeep") } | Remove-Item -Recurse -Force
    Copy-Item -Force -Recurse (Join-Path $nested.FullName "*") $destDir
    $server = Join-Path $destDir "scrcpy-server"
    if (-not (Test-Path $server)) {
        $found = Get-ChildItem -File $destDir | Where-Object { $_.Name -like "scrcpy-server*" } | Select-Object -First 1
        if ($found) { Copy-Item -Force $found.FullName $server }
    }
    Set-Content -Path $versionFile -Value $ver -NoNewline
    if (-not (Test-FileOk $bin)) { throw "windows scrcpy binary missing after install: $bin" }
    Write-Step "installed windows scrcpy $ver → $destDir"
}

# ocrs models (https://github.com/robertknight/ocrs-models, Apache-2.0), pinned by checksum.
# ONNX, as the ocrs author publishes them since withdrawing the .rten files
# (https://github.com/robertknight/ocrs/issues/282).
$OcrModels = @{
    "text-detection.onnx"   = "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe"
    "text-recognition.onnx" = "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5"
}

# The optional second text engine: PaddleOCR's own ONNX files (Apache-2.0), pinned by revision and checksum.
$PaddleModels = @{
    "detection.onnx" = @("PP-OCRv6_small_det_onnx/resolve/28fe5895c24fd108c19eb3e8479f4ab385fbfc62/inference.onnx", "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e")
    "detection.yml" = @("PP-OCRv6_small_det_onnx/resolve/28fe5895c24fd108c19eb3e8479f4ab385fbfc62/inference.yml", "193f435274bf9f0b5f71a929bbfbcf148282df7e633b34e7c373e8f44741b516")
    "recognition.onnx" = @("PP-OCRv6_small_rec_onnx/resolve/b8f84f0b80c529de40b4fbb3544b84fa7233a513/inference.onnx", "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634")
    "recognition.yml" = @("PP-OCRv6_small_rec_onnx/resolve/b8f84f0b80c529de40b4fbb3544b84fa7233a513/inference.yml", "ab078671bb49f06228eadccd34f1bb501e157f7a047095ffb943ba81512c77d1")
}

function Install-OcrModels {
    foreach ($name in $OcrModels.Keys) {
        Install-Model "ocr" $name "https://ocrs-models.s3-accelerate.amazonaws.com/$name" $OcrModels[$name]
    }
}

function Install-PaddleModels {
    foreach ($name in $PaddleModels.Keys) {
        Install-Model "ocr-paddle" $name "https://huggingface.co/PaddlePaddle/$($PaddleModels[$name][0])" $PaddleModels[$name][1]
    }
}

function Install-Model([string]$Folder, [string]$Name, [string]$Url, [string]$Sum) {
    $destDir = Join-Path $Root "dist\windows\vendor\$Folder"
    New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    $dest = Join-Path $destDir $Name
    if ((Test-FileOk $dest) -and ((Get-FileHash -Algorithm SHA256 $dest).Hash.ToLower() -eq $Sum) -and -not $Force) {
        Write-Step "skip ocr model (present): $dest"
        return
    }
    $file = Join-Path $TempDir "downloads\$Folder-$Name"
    Get-Download $Url $file
    if ((Get-FileHash -Algorithm SHA256 $file).Hash.ToLower() -ne $Sum) {
        Remove-Item -Force $file
        throw "checksum mismatch for $Name (download removed; run again)"
    }
    Copy-Item -Force $file $dest
    Write-Step "installed ocr model → $dest"
}

New-Item -ItemType Directory -Force -Path (Join-Path $TempDir "downloads") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $TempDir "extract") | Out-Null
Write-Step "temp cache: $TempDir"
Write-Step "target: $Target"

if ($PaddleOcr) {
    Install-PaddleModels
    Write-Step "done. Choose PaddleOCR in Settings → Text reading."
    exit 0
}

$targets = if ($Target -eq "all") { @("windows") } else { @($Target) }
# Linux packs need bash/tar; on native Windows we only fetch windows vendor.
if ($Target -eq "linux" -or $Target -eq "all") {
    Write-Host "! Linux packs: run scripts/fetch-deps.sh (or make fetch-deps) from WSL/Linux."
}

foreach ($t in $targets) {
    if ($t -eq "windows") {
        Install-WindowsAdb
        Install-WindowsScrcpy
        Install-OcrModels
    }
}

Write-Step "done. Cache under .\temp\; Windows binaries under dist\windows\vendor\."
