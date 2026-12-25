#!/bin/bash
# compara-op.sh VARIAVEL "1 0 0 1": mesma versão e mesmo preparo, muda só uma opção; mostra FPS, CPU por quadro e paradas
# das threads do jogo (perf, se liberado). A versão tem de estar em rt/ e preparada.
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; V=$1; i=0
soma(){ cat /proc/$1/task/*/stat 2>/dev/null | awk '{sub(/^.*\) /,""); s+=$12+$13} END{print s}'; }
for m in ${2:-1 0 0 1}; do
  i=$((i+1)); N=o-$m-$i; pgrep -f "vodka\.exe run" >/dev/null && { echo OCUPADO; exit 1; }
  bash "$D/mede.sh" $N 72 $V=$m > $T/x.txt 2>&1 & C=$!
  sleep 48; P=$(for p in $(pgrep -f "vodka\.exe run.*--execute"); do echo "$(ls /proc/$p/task | wc -l) $p"; done | sort -n | tail -1 | cut -d' ' -f2)
  J=$(for t in /proc/$P/task/*; do [ "$(cat $t/comm)" = title-main ] && echo ${t##*/}; done | paste -sd,)
  a=$(soma $P); q0=$(date +%s.%N)
  perf stat -x, -t $J -o $T/x.csv -e "{cpu_core/cycles/u,cpu_core/icache_tag.stalls/u,cpu_core/icache_data.stalls/u,cpu_core/instructions/u,cpu_core/dtlb_load_misses.walk_active/u}" -- sleep 18 2>/dev/null
  b=$(soma $P); q1=$(date +%s.%N); H=$(awk '/AnonHugePages/{s+=$2} END{print s/1024}' /proc/$P/smaps_rollup); wait $C; rm -f $T/med/$N/*.png
  python3 -I - $T/med/$N/log $a $b $q0 $q1 "$N" "$(grep -o 'queda=.*' $T/x.txt) huge=${H}MB" $T/x.csv <<'PY'
import sys,re,datetime as d
f,a,b,q0,q1,N,q,c=sys.argv[1:]; a,b=int(a),int(b); q0,q1=float(q0),float(q1); v=[]
for s in open(f,errors="replace"):
    k=re.search(r"([0-9.]+) fps, ([0-9.]+) ms/frame.*?([0-9.]+) draws/frame",s)
    if k:
        t=d.datetime.fromisoformat(re.search(r"20\d\d-\S+?Z",s)[0].replace("Z","+00:00")).timestamp()
        if q0<=t<=q1+1: v.append(tuple(map(float,k.groups())))
if not v: print(N,"SEM QUADROS",q); sys.exit()
n=len(v); fps=sum(x[0] for x in v)/n; Q=fps*(q1-q0); e={}
for l in open(c):
    p=l.split(",")
    if len(p)>3 and p[0].replace(".","").isdigit(): e[p[2].split("/")[-2]]=float(p[0])
y=e.get("cycles",0)
s=" | jogo: "+f"{y/Q/1e6:.0f} Mciclos/quadro, IPC {e['instructions']/y:.3f}, codigo-endereco {100*e['icache_tag.stalls']/y:.1f}%, codigo-dados {100*e['icache_data.stalls']/y:.1f}%, dTLB {100*e['dtlb_load_misses.walk_active']/y:.1f}%" if y else ""
print(f"{N}: {fps:.1f} FPS, {sum(x[2] for x in v)/n:.0f} desenhos, CPU por quadro {10*(b-a)/Q:.1f} ms{s} | {q}",flush=True)
PY
done; echo FIM
