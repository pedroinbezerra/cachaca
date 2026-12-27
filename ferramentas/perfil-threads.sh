#!/bin/bash
# perfil-threads.sh NOME: abre a versão compilada na cena fixa e grava, por 12 s, em que endereço cada thread está
# (precisa de kernel.perf_event_paranoid <= 2). Saída em ~/.cache/vodka-motor/med/NOME.
D="$(cd "$(dirname "$0")" && pwd)"; N=$1; shift; M=$HOME/.cache/vodka-motor/med/$N
bash "$D/ciclo.sh" $N 50 "$@" > /tmp/ciclo-$N.txt 2>&1 & C=$!
rm -rf /tmp/perf-$N; mkdir -p /tmp/perf-$N; P=
for i in $(seq 200); do kill -0 $C 2>/dev/null || break; P=$(pgrep -f "vodka\.exe run.*--execute" | while read p; do echo "$(grep -c . /proc/$p/task/*/comm 2>/dev/null | wc -l) $p"; done | sort -n | tail -1 | cut -d' ' -f2); [ -n "$P" ] && [ $(sed 's/\x1b\[[0-9;]*m//g' ~/.cache/vodka/last-run.log | grep -oE "[0-9.]+ fps, " | wc -l) -ge 3 ] && break; sleep 1; done
sleep 14
cat /proc/$P/maps > /tmp/perf-$N/maps; for t in /proc/$P/task/*; do echo "${t##*/} $(cat $t/comm)"; done > /tmp/perf-$N/threads
perf record -q -e cycles:u -F 997 -p $P -o /tmp/perf-$N/data -- sleep 12 2>&1 | tail -3
wait $C; tail -8 /tmp/ciclo-$N.txt | cut -c1-200; mkdir -p $M; mv /tmp/perf-$N/* $M/; E=$D/../vodka/target/x86_64-pc-windows-msvc/release; cmp -s $E/vodka.exe ~/.cache/vodka-motor/rt/vodka.exe && cp -p $E/vodka.{exe,pdb} $M/ || echo "sem exe/pdb: a compilação não é a que rodou"; rm -rf /tmp/perf-$N /tmp/ciclo-$N.txt; ls -la $M | tail -8
