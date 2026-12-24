#!/bin/bash
# compara.sh VOLTAS: intercala os modos; retoma se a energia cair (pula os que já têm log completo)
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor
S="LARP_ALIAS_SHARE=1 LARP_ALIAS_TILED=1"; R="VODKA_RAIOS_SOB_DEMANDA=1"
for v in $(seq ${1:-3}); do for m in sem pag raios tudo; do
  [ $((v%2)) = 0 ] && m=$(echo "sem tudo pag raios raios pag tudo sem" | awk -v m=$m '{for(i=1;i<=4;i++)if($(2*i-1)==m)print $(2*i)}')
  N=c-$m-$v; [ -f $T/med/$N/ok ] && continue
  case $m in sem) x="LARP_ALIAS_SHARE=0";; pag) x="$S";; raios) x="LARP_ALIAS_SHARE=0 $R";; tudo) x="$S $R";; esac
  bash "$D/mede.sh" $N 62 $x | grep "^==" ; touch $T/med/$N/ok; rm -f $T/med/$N/*.png; sync
done; done; echo FIM
