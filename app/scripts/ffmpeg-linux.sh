#!/usr/bin/env bash
# Compila el FFmpeg que va dentro de los instaladores de Linux: solo lo que
# usa friendzz (leer la cámara y la pantalla, y comprimir H.264 con la
# gráfica), bajo LGPL
# y sin depender del FFmpeg que tenga cada distribución.
#
#     scripts/ffmpeg-linux.sh <carpeta de destino>
#
# Deja en <destino> las cabeceras y bibliotecas para compilar la app (con
# PKG_CONFIG_PATH=<destino>/lib/pkgconfig) y en <destino>/dist las
# bibliotecas que se copian al instalador.
#
# Necesita: gcc, make, pkg-config, meson, ninja, nasm, curl y las cabeceras
# de libdrm (libdrm-dev) y de X11 para leer la pantalla (libxcb1-dev,
# libxcb-shm0-dev y libxcb-xfixes0-dev).
set -euo pipefail

FFMPEG=8.1.3
# libva va también dentro, y lo más nueva posible: una libva carga los
# controladores de gráfica hechos para versiones anteriores, pero no los de
# versiones posteriores a ella.
LIBVA=2.24.1
# Cabeceras de NVIDIA; estas valen para sus controladores desde el 470.
NVCODEC=11.1.5.3

prefix=$(mkdir -p "$1" && cd "$1" && pwd)
work="$prefix/src"
jobs=$(nproc)
mkdir -p "$work"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"

fetch() { # dirección, carpeta
    if [ ! -d "$work/$2" ]; then
        mkdir -p "$work/$2"
        curl -fsSL --retry 3 "$1" | tar -xz --strip-components=1 -C "$work/$2"
    fi
}

fetch "https://github.com/intel/libva/archive/refs/tags/$LIBVA.tar.gz" libva
fetch "https://github.com/FFmpeg/nv-codec-headers/archive/refs/tags/n$NVCODEC.tar.gz" nv-codec-headers
fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.gz" ffmpeg

# Los controladores se buscan donde los deja cada distribución. (La carpeta
# `build` de libva ya existe y es otra cosa: se compila en una aparte.)
drivers=/usr/lib/x86_64-linux-gnu/dri:/usr/lib64/dri:/usr/lib/dri:/usr/lib/x86_64-linux-gnu/dri-nonfree
[ -d "$work/libva/_obj" ] || meson setup "$work/libva/_obj" "$work/libva" \
    --prefix "$prefix" --libdir lib --buildtype release \
    -Ddriverdir="$drivers" \
    -Dwith_x11=no -Dwith_glx=no -Dwith_wayland=no -Dwith_win32=no -Denable_docs=false
ninja -C "$work/libva/_obj" install

make -C "$work/nv-codec-headers" install PREFIX="$prefix" >/dev/null

cd "$work/ffmpeg"
./configure \
    --prefix="$prefix" --libdir="$prefix/lib" \
    --enable-shared --disable-static --enable-pic \
    --disable-programs --disable-doc --disable-debug \
    --disable-autodetect --disable-everything --disable-network \
    --disable-avfilter --disable-swresample \
    --enable-avdevice --enable-swscale \
    --enable-indev=v4l2,xcbgrab \
    --enable-libxcb --enable-libxcb-shm --enable-libxcb-xfixes \
    --enable-decoder=mjpeg,rawvideo \
    --enable-vaapi --enable-ffnvcodec --enable-nvenc \
    --enable-encoder=h264_vaapi,h264_nvenc
make -j"$jobs"
make install

# Lo que va al instalador, cada biblioteca con el nombre por el que se la
# busca al arrancar.
rm -rf "$prefix/dist"
mkdir -p "$prefix/dist"
for lib in avcodec avdevice avformat avutil swscale va va-drm; do
    real=$(readlink -f "$prefix/lib/lib$lib.so")
    soname=$(objdump -p "$real" | awk '/SONAME/ { print $2 }')
    cp "$real" "$prefix/dist/$soname"
    strip --strip-unneeded "$prefix/dist/$soname"
done
ls -l "$prefix/dist"
# Las fuentes y lo compilado a medias ya no hacen falta.
rm -rf "$work"
