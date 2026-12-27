#!/bin/bash
# prepara pelo lançador (jogo fechado) e abre o jogo N vezes; retoma de onde parou se a energia cair
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; R="$D/resultados.txt"; C=$T/data/7952987A/crashes.log
M="$(stat -c '%s %Y' $T/rt/vodka.exe)"
if [ "$(cat ~/.cache/vodka/preparado)" != "$M" ]; then
  bash "$D/config.sh"; XDG_CONFIG_HOME=$T/xdg ${LANCADOR:-$HOME/.local/bin/lancador} preparar > $T/prep.txt 2>&1 & L=$!; a=$(date +%s)
  while [ "$(cat ~/.cache/vodka/preparado)" != "$M" ]; do sleep 1; kill -0 $L 2>/dev/null || { echo "LANCADOR FECHOU"; exit 1; }; [ $(( $(date +%s)-a )) -gt ${LIMITE:-500} ] && { echo "PREPARO LONGO"; kill $L; exit 1; }; done
  kill $L; echo "preparado em $(( $(date +%s)-a )) s"; sync
fi
for i in $(seq ${1:-8}); do
  grep -q "^$M #$i " $R 2>/dev/null && continue
  n=48; [ $i = 1 ] && n=100; a=$(stat -c %s $C); A=$(bash "$D/testa.sh" $n $T/a$i.log 2>/dev/null | tr '\n' ' '); b=$(stat -c %s $C)
  echo "$M #$i $(date +%T) [$A] queda=$([ $a = $b ] && echo nao || echo SIM) quadros=$(grep -c 'fps,' $T/a$i.log) anel=$(grep -oE 'waited_ms=[0-9]+|ring is not made' $T/a$i.log | grep -vE 'waited_ms=[0-9]+\.' | head -1) placa=$(grep -c 'device removed' $T/a$i.log)" | tee -a $R; sync -d $R; sleep 2
done; echo TERMINOU
