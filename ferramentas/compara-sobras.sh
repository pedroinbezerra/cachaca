#!/bin/bash
# compara-sobras.sh VOLTAS: geometria sob demanda (geo) e blocos de textura de 32 MB (bloco), intercalados.
# Retoma se a energia cair: pula os que já têm log completo. Ler com: PREFIXO=s le-compara.py
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor
G="VODKA_GEOMETRIA_SOB_DEMANDA=1"; B="LARP_TEX_BLOCK_MB=32"
for v in $(seq ${1:-2}); do
  [ $((v%2)) = 1 ] && ordem="sem geo bloco ambos" || ordem="ambos bloco geo sem"
  for m in $ordem; do
    N=s-$m-$v; [ -f $T/med/$N/ok ] && continue
    case $m in sem) x="VODKA_GEOMETRIA_SOB_DEMANDA=0";; geo) x="$G";; bloco) x="$B";; ambos) x="$G $B";; esac
    r=$(bash "$D/mede.sh" $N 62 $x | grep "^=="); echo "$r"; [ -n "$r" ] || { echo NAO-RODOU; exit 1; }
    touch $T/med/$N/ok; rm -f $T/med/$N/*.png; sync -d $T/med/$N/log
  done
done; echo FIM
