# Fetches a full Windows FFmpeg build and places only ffmpeg.exe in src-tauri/bin.
# The release build bundles that binary as a Tauri resource.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$binDir = Join-Path $root "src-tauri\bin"
$outFile = Join-Path $binDir "ffmpeg.exe"
$url = if ($env:GLINT_FFMPEG_URL) { $env:GLINT_FFMPEG_URL } else { "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip" }

if ((Test-Path $outFile) -and -not $env:GLINT_FFMPEG_FORCE) {
    & $outFile -hide_banner -version | Select-Object -First 1
    Write-Host "FFmpeg already present at $outFile"
    exit 0
}

New-Item -ItemType Directory -Force -Path $binDir | Out-Null
$work = Join-Path ([System.IO.Path]::GetTempPath()) ("glint-ffmpeg-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $work | Out-Null
$zip = Join-Path $work "ffmpeg.zip"

try {
    Write-Host "Downloading FFmpeg engine..."
    Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
    Expand-Archive -Path $zip -DestinationPath $work -Force
    $exe = Get-ChildItem -Path $work -Recurse -Filter "ffmpeg.exe" | Select-Object -First 1
    if (-not $exe) { throw "ffmpeg.exe was not found in the downloaded archive." }
    Copy-Item $exe.FullName $outFile -Force
    & $outFile -hide_banner -version | Select-Object -First 1
    Write-Host "Saved engine to $outFile"
}
finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
