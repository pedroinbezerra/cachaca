#!/bin/bash
# manchas.sh ROTULO...: abre uma versão por rótulo e anota o horário, para cruzar com quem está olhando a tela.
# inteiras = divide só quando a menor cabe toda nas mesmas páginas; blocos = divide sem ladrilhos, limitado aos bytes em comum.
# corrige = as duas economias + correção; imagens = só imagens dividindo memória, sem correção; raios = só ray tracing sob demanda.
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; i=${INICIO:-0}
for m in "$@"; do
  i=$((i+1)); N=m-$i-$m
  case $m in
    corrige) x="LARP_ALIAS_SHARE=1 LARP_ALIAS_TILED=1 VODKA_RAIOS_SOB_DEMANDA=1 VODKA_TROCA_SEGURA=1";;
    imagens) x="LARP_ALIAS_SHARE=1 LARP_ALIAS_TILED=1 VODKA_RAIOS_SOB_DEMANDA=0 VODKA_TROCA_SEGURA=0";;
    raios) x="LARP_ALIAS_SHARE=0 LARP_ALIAS_TILED=0 VODKA_RAIOS_SOB_DEMANDA=1 VODKA_TROCA_SEGURA=0";;
    inteiras) x="LARP_ALIAS_SHARE=1 LARP_ALIAS_TILED=1 LARP_ALIAS_SHARE_MIN=1.0 VODKA_RAIOS_SOB_DEMANDA=1 VODKA_TROCA_SEGURA=1";;
    blocos) x="LARP_ALIAS_SHARE=1 LARP_ALIAS_TILED=0 VODKA_RAIOS_SOB_DEMANDA=1 VODKA_TROCA_SEGURA=1";;
  esac
  echo "abertura $i inicio $(date +%T) $m"; r=$(bash "$D/mede.sh" $N 66 $x 2>/dev/null | grep "^==")
  echo "abertura $i fim $(date +%T) $r fps: $(grep -oE '[0-9.]+ fps, ' $T/med/$N/log | tail -4 | tr -d '\n')"; rm -f $T/med/$N/*.png; sleep 3
done; echo FIM
