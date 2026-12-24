#!/bin/bash
# uso: mede.sh NOME SEGUNDOS [VAR=valor ...]: abre, mede VRAM e FPS, guarda log e fotos em ~/.cache/vodka-motor/med/NOME
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; N=$1; s=$2; shift 2; M=$T/med/$N; mkdir -p $M; rm -f $M/* $T/fotos/*
C=$T/data/7952987A/crashes.log; a=$(stat -c %s $C)
bash "$D/testa.sh" $s $M/log "$@" 2>/dev/null
b=$(stat -c %s $C); for f in $(ls -S $T/fotos/*.png 2>/dev/null | head -12); do [ $(stat -c %s $f) -gt 100000 ] && mv $f $M/; done; rm -f $T/fotos/*
echo "== $N $* queda=$([ $a = $b ] && echo nao || echo SIM)"; grep -oE "[0-9.]+ fps, |[0-9.]+ draws/frame" $M/log | paste - - | tail -7 | tr '\n' ';'; echo
grep "card memory summary" $M/log | tail -2 | grep -oE "pools=[A-Za-z0-9 ,]*[0-9]|(card|heaps|taken|kept|geometry_live|free_in_layer_heaps)_mb=[0-9]+" | tr '\n' ' '; echo
grep "nossa camada" $M/log | tail -1 | grep -oE "na placa [^;]*;"; grep -E "poolheap|alias pool" $M/log | cut -c12-420 | head -5
