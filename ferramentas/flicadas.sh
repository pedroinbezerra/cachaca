#!/bin/bash
# flicadas.sh "NOME [VAR=valor ...]" ...: abre a cena fixa por item, fotografa quadros seguidos e conta as flicadas.
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; i=0
for c in "$@"; do
  set -- $c; n=$1; shift; i=$((i+1)); M=$T/med/f-$i-$n; mkdir -p $M; rm -f $T/fotos/*.png
  echo "abertura $i $n inicio $(date +%T)"
  bash "$D/testa.sh" 66 $M/log LARP_CAPTURE_FRAMES=240 "$@" > $M/saida.txt 2>&1 & C=$!
  sleep 45; touch $T/fotos/now; wait $C
  echo "  $(python3 -I "$D/acha-flicadas.py" $T/fotos $M/flicadas.png 2>&1 | tail -1); fps $(grep -oE '[0-9.]+ fps, ' $M/log | tail -5 | tr -d '\n'); fim $(date +%T)"
  rm -f $T/fotos/*.png
done; echo "Xid $(journalctl -k --since '-15 min' --no-pager | grep -c Xid)"; echo FIM
