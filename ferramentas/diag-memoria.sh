#!/bin/bash
# diag-memoria.sh NOME [VAR=valor]: cena fixa; quanto do tempo é do sistema (stime), faltas de página por quadro,
# e em que região de memória caem as leituras que esperam a RAM (perf mem). smaps só no fim: ler antes trava o jogo.
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; N=$1; shift; O=$T/med/$N.diag; rm -rf $O; mkdir -p $O
bash "$D/mede.sh" $N 78 "$@" > $O/mede.txt 2>&1 & C=$!
sleep 48; P=$(for p in $(pgrep -f "vodka\.exe run.*--execute"); do echo "$(ls /proc/$p/task | wc -l) $p"; done | sort -n | tail -1 | cut -d' ' -f2)
f(){ for t in /proc/$P/task/*; do echo "$(cat $t/comm | tr ' ' _) $(sed 's/^.*) //' $t/stat | cut -d' ' -f8,10,12,13)"; done > $1 2>/dev/null; }
f $O/a; sleep 8; f $O/b
J=$(for t in /proc/$P/task/*; do [ "$(cat $t/comm)" = title-main ] && echo ${t##*/}; done | paste -sd,)
perf record -q -d -e "cpu_core/mem-loads,ldlat=128/Pu" -c 2003 -t $J -o $O/mem -- sleep 6 2> $O/erro
timeout 4 perf trace -s -p $P -- sleep 2 > $O/chamadas 2>&1
cat /proc/$P/smaps > $O/smaps; wait $C; rm -f $T/med/$N/*.png
python3 -I - $O <<'PY'
import sys,collections
O=sys.argv[1]; r=lambda f:[l.split() for l in open(O+"/"+f)]
a,b=r("a"),r("b"); S=collections.defaultdict(lambda:[0]*4)
for x,y in zip(a,b):
    if x[0]==y[0]:
        for i in range(4): S[x[0]][i]+=int(y[i+1])-int(x[i+1])
print("em 8 s: thread, faltas leves/s, graves/s, usuario %, sistema %")
for k,v in sorted(S.items(),key=lambda z:-z[1][2]-z[1][3])[:12]: print(f"  {k:18} {v[0]/8:8.0f} {v[1]/8:6.0f} {v[2]/8:7.0f} {v[3]/8:7.0f}")
PY
echo FIM
