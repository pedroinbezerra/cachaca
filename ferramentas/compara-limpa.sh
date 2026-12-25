#!/bin/bash
# compara-limpa.sh VOLTAS: sem economias de VRAM (sem), as instaladas (tudo) e com os cortes novos (ambos).
# Ordem invertida a cada volta; retoma se a energia cair. Ler com: PREFIXO=l le-compara.py
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor
E="LARP_ALIAS_SHARE=1 LARP_ALIAS_TILED=1 VODKA_RAIOS_SOB_DEMANDA=1"
for v in $(seq ${1:-3}); do
  [ $((v%2)) = 1 ] && ordem="sem tudo ambos" || ordem="ambos tudo sem"
  for m in $ordem; do
    N=l-$m-$v; [ -f $T/med/$N/ok ] && continue
    case $m in sem) x="LARP_ALIAS_SHARE=0 LARP_ALIAS_TILED=0 VODKA_RAIOS_SOB_DEMANDA=0";; tudo) x="$E";; ambos) x="$E VODKA_GEOMETRIA_SOB_DEMANDA=1 LARP_TEX_BLOCK_MB=32";; esac
    for t in 1 2 3; do
      r=$(bash "$D/mede.sh" $N 62 $x 2>/dev/null | grep "^=="); echo "$r tentativa=$t"
      # Vale só se abriu o jogo de teste (não o do usuário), não caiu e chegou aos quadros.
      grep -q "vodka-motor.rt.SDL3" $T/med/$N/log 2>/dev/null && [[ "$r" == *queda=nao* ]] && [ $(grep -c "fps, " $T/med/$N/log) -ge 5 ] && break
      cp $T/jogo.txt $T/med/falha-$N-$t.txt; [ $t = 3 ] && { echo NAO-RODOU; exit 1; }; sleep 3
    done
    touch $T/med/$N/ok; rm -f $T/med/$N/*.png; sync -d $T/med/$N/log
  done
done; echo FIM
