#!/bin/zsh
# Vuelve a tomar las capturas del README, con datos inventados: script/capturas/capturar.sh [escena…]
#
# Cada escena corre en su propio HOME, con agentes y `gh` de mentira. La ventana se dibuja
# fuera de la pantalla: no interrumpe, ni toca la kuaky que tengas abierta. Solo macOS, con
# cwebp (brew install webp). La portada va aparte: script/capturas/portada.sh.
set -e
cd ${0:A:h}/../..
repo=$PWD out=$PWD/docs/capturas work=$PWD/target/capturas
export PYTHONDONTWRITEBYTECODE=1
cargo build -p kuaky --features screenshot --locked
rm -rf $work
mkdir -p $out $work

typeset -A size extra
size=(chat 1100x780 usage 1100x700 map 1100x640 pr 1100x740 compare 1100x640)
extra=(usage KUAKY_DEMO_HOME=1 compare KUAKY_DEMO_COLLAPSED=1)

shoot() {
    local scene=$1 theme=$2 name=$1-$3 home=$work/$1-$3/home
    mkdir -p $work/$name/ipc $work/$name/tmp
    /usr/bin/python3 script/capturas/casa.py $home
    (cd $home/code/tienda && env -i HOME=$home PATH=/usr/bin:/bin SHELL=/bin/zsh TMPDIR=$work/$name/tmp LANG=en_US.UTF-8 \
        KUAKY_IPC_DIR=$work/$name/ipc KUAKY_THEME=$theme KUAKY_WINDOW_SIZE=$size[$scene] KUAKY_DEMO_README=$scene ${=extra[$scene]} \
        KUAKY_SCREENSHOT=$work/$name.png KUAKY_SCREENSHOT_SCALE=2 KUAKY_SCREENSHOT_DELAY=11 \
        PYTHONDONTWRITEBYTECODE=1 $repo/target/debug/kuaky $home/code/tienda > $work/$name.log 2>&1)
    [[ -s $work/$name.png ]] || { echo "sin captura: $name (mira $work/$name.log)"; return 1 }
    cwebp -quiet -lossless -m 6 $work/$name.png -o $out/$name.webp && echo $name
}

scenes=($@)
(( $#scenes )) || scenes=(chat usage map pr compare)
for scene in $scenes; do
    shoot $scene Sumi oscuro &
    shoot $scene Papel claro &
done
wait
for scene in $scenes; do [[ -s $work/$scene-oscuro.png && -s $work/$scene-claro.png ]] || exit 1; done
