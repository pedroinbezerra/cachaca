#!/bin/bash
# Fecha só o que os testes deixaram aberto no Proton: tem a marca do teste (LARP_INPUT_SCRIPT)
# no ambiente. O xalia.exe zumbi não deixa ler o ambiente: vale o que nasceu junto do explorer.exe de um teste.
M=""; E=""
for p in $(pgrep -u "$USER" "\.exe$|wineserver"); do
  tr '\0' '\n' 2>/dev/null < /proc/$p/environ | grep -q "^LARP_INPUT_SCRIPT=" || continue
  M="$M $p"; [ "$(cat /proc/$p/comm)" = explorer.exe ] && E="$E $(ps -o etimes= -p $p)"
done 2>/dev/null
for p in $(pgrep -u "$USER" -x xalia.exe); do
  t=$(ps -o etimes= -p $p); for e in $E; do [ $((t-e)) -ge -3 ] && [ $((t-e)) -le 3 ] && { M="$M $p"; break; }; done
done
[ -n "$M" ] && kill -9 $M 2>/dev/null; echo "sobras de teste fechadas: $(echo $M | wc -w)"
