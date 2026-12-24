#!/bin/zsh
# Vuelve a hacer la portada del README, en español e inglés, clara y oscura.
# Necesita Google Chrome, cwebp (brew install webp) y conexión: la letra viene de Google Fonts.
set -e
cd ${0:A:h}/../..
work=$PWD/target/portada
rm -rf $work
mkdir -p $work docs/capturas
for name in es-claro es-oscuro en-claro en-oscuro; do
    # Con su propio perfil: no toca el Chrome que tengas abierto.
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless --user-data-dir=$work/$name --no-first-run \
        --window-size=1200,460 --force-device-scale-factor=2 --default-background-color=00000000 --hide-scrollbars \
        --virtual-time-budget=8000 --screenshot=$work/$name.png "file://$PWD/script/capturas/portada.html?$name" 2>/dev/null &
done
wait
for name in es-claro es-oscuro en-claro en-oscuro; do
    cwebp -quiet -lossless -m 6 $work/$name.png -o docs/capturas/portada-$name.webp
done
