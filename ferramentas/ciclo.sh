#!/bin/bash
# instala o exe compilado no runtime de teste, prepara pelo lançador e roda uma medida: ciclo.sh NOME SEG [VAR=..]
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; pgrep -f "vodka\.exe run" && exit 1
cmp -s $D/../vodka/target/x86_64-pc-windows-msvc/release/vodka.exe $T/rt/vodka.exe || cp -p $D/../vodka/target/x86_64-pc-windows-msvc/release/vodka.exe $T/rt/vodka.exe
timeout 150 bash "$D/bateria.sh" 0 || { echo SEM-PREPARO; exit 1; }
bash "$D/mede.sh" "$@"; tail -2 $T/data/7952987A/crashes.log | cut -c1-250; grep -E "larp-d3d:| ERROR " $T/med/$1/log | cut -c1-240 | sort | uniq -c | head -5; journalctl -k --since "-2min" --no-pager | grep -iE "xid|nvrm" | tail -4; ls $T/med/$1
