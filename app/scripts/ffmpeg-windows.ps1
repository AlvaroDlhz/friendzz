# Descarga el FFmpeg que va dentro del instalador de Windows: una
# compilación LGPL con bibliotecas aparte (las DLL se copian junto a la app).
#
#     scripts/ffmpeg-windows.ps1 <carpeta de destino>
#
# Deja en <destino> las cabeceras, las bibliotecas para enlazar (se usa con
# FFMPEG_DIR=<destino>) y en <destino>\bin las DLL.
param([Parameter(Mandatory = $true)][string]$Destino)
$ErrorActionPreference = 'Stop'

# Una compilación concreta, con su huella: así no cambia sin que se note.
$Url = 'https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1.zip'
$Sha256 = 'ee25bbe9f737686b2184ff119cada3f3db3371e73d9a5839c63feaee84537d4e'

if (Test-Path "$Destino\bin\*.dll") {
    Write-Host "FFmpeg ya está en $Destino"
    exit 0
}
$zip = Join-Path ([IO.Path]::GetTempPath()) 'friendzz-ffmpeg.zip'
$tmp = Join-Path ([IO.Path]::GetTempPath()) 'friendzz-ffmpeg'
Invoke-WebRequest -Uri $Url -OutFile $zip
$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
if ($hash -ne $Sha256) {
    throw "La descarga de FFmpeg no es la esperada: $hash"
}
if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
Expand-Archive -Path $zip -DestinationPath $tmp
$root = Get-ChildItem $tmp | Select-Object -First 1
New-Item -ItemType Directory -Force $Destino | Out-Null
foreach ($part in 'include', 'lib') {
    Copy-Item -Recurse -Force (Join-Path $root.FullName $part) $Destino
}
# Solo las DLL: los programas de FFmpeg no hacen falta.
New-Item -ItemType Directory -Force "$Destino\bin" | Out-Null
Copy-Item -Force (Join-Path $root.FullName 'bin\*.dll') "$Destino\bin"
Get-ChildItem "$Destino\bin"
