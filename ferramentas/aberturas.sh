#!/bin/bash
# aberturas.sh N: abre o jogo N vezes, alternando PROTON_USE_XALIA=0/1, e fecha no primeiro quadro.
# Se passar 14 s sem quadro, anota onde cada thread está parada (threads-*.txt).
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; O=$T/aberturas; mkdir -p $O; L=~/.cache/vodka/last-run.log
[ "$(cat ~/.cache/vodka/preparado)" = "$(stat -c '%s %Y' $T/rt/vodka.exe)" ] || { echo SEM-PREPARO; exit 1; }
for i in $(seq ${1:-8}); do
  pgrep -f "vodka\.exe run.*--execute" >/dev/null && { echo JOGO-ABERTO; exit 1; }
  x=$((i%2)); bash "$D/config.sh" PROTON_USE_XALIA=$x; : > $L; a=$(date +%s)
  XDG_CONFIG_HOME=$T/xdg ~/.local/bin/lancador jogar > $O/$i.txt 2>&1 & J=$!
  r=PRESO; s=0
  while [ $(( $(date +%s)-a )) -lt 42 ]; do
    grep -qE "[0-9.]+ fps, " $L && { r=ok; break; }; grep -q "unhandled exception" $O/$i.txt && { r=CAIU; break; }
    t=$(( $(date +%s)-a )); if [ $t -ge 18 ] && [ $s = 0 ]; then s=1
      for p in $(pgrep -f "vodka\.exe run.*--execute"; pgrep wineserver); do for k in /proc/$p/task/*; do echo "$p ${k##*/} $(cat $k/comm) $(cut -d')' -f2 $k/stat | cut -d' ' -f2,13,14) $(cat $k/wchan) $(cut -d' ' -f1-4 $k/syscall)"; done; done > $O/threads-$i.txt 2>/dev/null; fi
    sleep 0.5
  done
  echo "#$i xalia=$x $r em $(( $(date +%s)-a )) s; ultima linha: $(sed 's/\x1b\[[0-9;]*m//g' $L | tail -1 | cut -c12-120)"; cp $L $O/$i.log
  kill $J 2>/dev/null; for p in $(pgrep -f "vodka\.exe run.*--execute"); do tr '\0' '\n' < /proc/$p/environ 2>/dev/null | grep -q "^LARP_INPUT_SCRIPT=" && kill -9 $p; done 2>/dev/null
  bash "$D/limpa-sobras.sh" >/dev/null; sleep 2
done; echo FIM
