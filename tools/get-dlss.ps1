# Fetches NVIDIA Streamline SDK & DLSS runtime DLLs from github.com/NVIDIA-RTX/Streamline
# into %LOCALAPPDATA%\victory\streamline (with NVIDIA Authenticode verification).
param(
    [string]$StreamlineTag = 'v2.14.16',
    [string]$To = '',
    [switch]$SkipSignatureCheck
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$dataDir = if ($env:VKTORY_DATA) { $env:VKTORY_DATA } elseif ($env:VICTORY_HOME) { $env:VICTORY_HOME } else { Join-Path $env:LOCALAPPDATA 'victory' }
$sl = if ($To) { $To } else { Join-Path $dataDir 'streamline' }
$bin = Join-Path $sl 'bin\x64'
$dlls = 'sl.interposer.dll', 'sl.common.dll', 'sl.dlss.dll', 'sl.dlss_g.dll', 'sl.reflex.dll', 'sl.pcl.dll', 'nvngx_dlss.dll', 'nvngx_dlssg.dll'

function Get-File([string]$Url, [string]$Dest) {
    New-Item -ItemType Directory -Force (Split-Path $Dest) | Out-Null
    $part = "$Dest.part"
    if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
        & curl.exe --location --fail --silent --show-error --progress-bar --output $part $Url
        if ($LASTEXITCODE -ne 0) { Remove-Item $part -ErrorAction SilentlyContinue; throw "could not download $Url" }
    } else {
        Invoke-WebRequest -Uri $Url -OutFile $part -UseBasicParsing -ErrorAction Stop
    }
    Move-Item $part $Dest -Force
}

function Assert-NvidiaSigned([string[]]$Names) {
    if ($SkipSignatureCheck) { Write-Host '  signature check skipped (-SkipSignatureCheck)'; return }
    $bad = @()
    foreach ($n in $Names) {
        $f = Join-Path $bin $n
        if (-not (Test-Path $f)) { continue }
        $sig = Get-AuthenticodeSignature -FilePath $f
        $who = if ($sig.SignerCertificate) { $sig.SignerCertificate.Subject } else { '' }
        if ($sig.Status -ne 'Valid' -or $who -notmatch 'NVIDIA') {
            $bad += "$n ($($sig.Status))"
            Remove-Item $f -Force -ErrorAction SilentlyContinue
        }
    }
    if ($bad) { throw "Not signed by NVIDIA, removed: $($bad -join '; ')" }
    Write-Host '  signatures: all valid, signed by NVIDIA'
}

Write-Host "NVIDIA Streamline $StreamlineTag (DLSS), from github.com/NVIDIA-RTX/Streamline -> $bin"
$missing = @($dlls | Where-Object { -not (Test-Path (Join-Path $bin $_)) })
if (-not $missing) {
    Write-Host "  already present: $bin"
} else {
    $url = "https://github.com/NVIDIA-RTX/Streamline/releases/download/$StreamlineTag/streamline-sdk-$StreamlineTag.zip"
    $zip = Join-Path $sl "streamline-sdk-$StreamlineTag.zip"
    Get-File $url $zip
    $into = Join-Path $sl 'streamline-unpacked'
    Expand-Archive -Path $zip -DestinationPath $into -Force -ErrorAction Stop
    $found = Get-ChildItem $into -Recurse -Filter 'sl.interposer.dll' |
        Where-Object { $_.FullName -match '\\bin\\x64\\sl\.interposer\.dll$' -and $_.FullName -notmatch '\\development\\' } |
        Select-Object -First 1
    if (-not $found) { throw 'Streamline archive missing bin\x64\sl.interposer.dll' }
    $top = Split-Path (Split-Path (Split-Path $found.FullName))
    New-Item -ItemType Directory -Force $bin | Out-Null
    Get-ChildItem (Join-Path $top 'bin\x64') -File |
        Where-Object { $dlls -contains $_.Name -or $_.Name -match 'license.*\.txt$' } |
        Copy-Item -Destination $bin -Force
    Copy-Item (Join-Path $top 'license.txt') $sl -Force -ErrorAction SilentlyContinue
    Remove-Item $into -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item $zip -Force -ErrorAction SilentlyContinue
}
Assert-NvidiaSigned $dlls
Write-Host 'Done. Vulkan DLSS is ready for the next run.'
