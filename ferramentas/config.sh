#!/bin/bash
# configuração de teste: a do usuário, com runtime e saves de teste
T=$HOME/.cache/vodka-motor; X=$T/xdg; mkdir -p $X/lancador $T/fotos; w(){ echo "Z:$(echo $1 | tr / '\\')"; }
printf '20s press A\n34s press A\n48s press A\n%b' "$EXTRA" > $T/roteiro.txt
python3 -I - ~/.config/lancador/config.ini $X/lancador/config.ini $T "$(w $T/roteiro.txt)" "$(w $T/fotos)" "$@" <<'PY'
import sys,re
a=sys.argv; s=open(a[1]).read(); s=re.sub(r"(?m)^#?\s*(data_dir|runtime|desenvolvedor)\s*=.*\n","",s)
s=f"data_dir = {a[3]}/data\nruntime = {a[3]}/rt\ndesenvolvedor = true\n"+s.rstrip()+f"\nLARP_INPUT_SCRIPT = {a[4]}\nLARP_CAPTURE = {a[5]}\n"
for v in a[6:]:
    k,x=v.split("=",1); s=re.sub(rf"(?m)^{k}\s*=.*\n","",s)
    s=f"{k} = {x}\n"+s if k.islower() else s+f"{k} = {x}\n"  # as opções do lançador ficam antes de [env]
open(a[2],"w").write(s)
PY
