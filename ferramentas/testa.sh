#!/bin/bash
# uso: testa.sh SEGUNDOS SAIDA.log [VAR=valor ...] — abre o jogo pelo lançador com saves de teste (nunca os do usuário)
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; X=$T/xdg; N=$1; O=$2; shift 2
pgrep -f "vodka\.exe run.*--execute" >/dev/null && { echo JOGO-ABERTO; exit 1; }
[ "$(cat ~/.cache/vodka/preparado)" = "$(stat -c '%s %Y' $T/rt/vodka.exe)" ] || { echo SEM-PREPARO; exit 1; }
bash "$D/config.sh" "$@"; export XDG_CONFIG_HOME=$X
# O jogo salva sozinho e muda a cena da abertura seguinte: volta sempre ao mesmo save (só o de teste).
S=$T/data/7952987A/saves; [ -d $T/cena-fixa ] && { rm -rf "$T/data/7952987A/saves"; cp -a $T/cena-fixa "$S"; }
I=$(date +%s); L=${LANCADOR:-$HOME/.local/bin/lancador}; : > ~/.cache/vodka/last-run.log; $L jogar > $T/jogo.txt 2>&1 & J=$!
for k in $(seq 90); do [ -s ~/.cache/vodka/last-run.log ] && break; sleep 1; done; echo "abriu apos $(( $(date +%s)-I )) s"; [ -s ~/.cache/vodka/last-run.log ] || echo NAO-ABRIU
# Se passar 18 s sem quadro, anota onde cada thread está parada (travada na abertura).
( sleep 18; grep -qE "[0-9.]+ fps, " ~/.cache/vodka/last-run.log || for p in $(pgrep -f "vodka\.exe run.*--execute"; pgrep wineserver); do for k in /proc/$p/task/*; do echo "$p ${k##*/} $(cat $k/comm) $(cut -d')' -f2 $k/stat | cut -d' ' -f2,13,14) $(cat $k/wchan) $(cut -d' ' -f1-4 $k/syscall)"; done; python3 -I "$D/donos.py" $p; done > $T/travada-$(date +%H%M%S).txt 2>/dev/null ) &
sleep $N; touch $T/fotos/now; sleep 4; sed 's/\x1b\[[0-9;]*m//g' ~/.cache/vodka/last-run.log > "$O"
kill $J 2>/dev/null; for p in $(pgrep -f "vodka\.exe run.*--execute"); do tr '\0' '\n' < /proc/$p/environ 2>/dev/null | grep -q "LARP_INPUT_SCRIPT=" && kill -9 $p; done 2>/dev/null
sync -d "$O"
bash "$D/limpa-sobras.sh"
