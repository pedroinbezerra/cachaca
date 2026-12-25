# Cachaça

**Um projeto de otimização** para rodar bem, no Linux, a **sua própria cópia** de um jogo de Xbox Series.

Não é um emulador. O processador do console é da mesma família do PC, então o código do jogo roda direto. Quem faz o jogo abrir é uma camada de compatibilidade, que parte do [vodka](https://github.com/skuza-oss/vodka): ela atende às funções do sistema do console e traduz os shaders. **O trabalho daqui está em cima disso:** trocar o caminho até a placa de vídeo, gastar menos memória e CPU, tirar engasgos e quedas e deixar tudo simples de usar.

A ideia não é buscar ganhos absurdos. É **deixar de perder desempenho por falta de otimização**, com os mesmos presets do console.

Hoje ele é feito para um jogo só, o GTA VI: parte das correções usa endereços do executável dele. O motor gráfico, a tradução de shaders e o lançador podem servir de base para outros.

**Este repositório não contém o jogo** nem ajuda a obtê-lo. Você precisa dos arquivos extraídos do seu console.

## O que foi feito

### Motor gráfico próprio em Vulkan
- O jogo inteiro desenha direto em Vulkan. Antes, cada comando virava DirectX 12 e o Proton o traduzia de novo.
- Memória, imagens, filas, cópias, ray tracing, pipelines e tela são nossos (`larp-vk` e `larp-d3d`). O Proton continua só para rodar o executável, que é de Windows.
- Os shaders são convertidos para o formato do Vulkan; os 30.987 do cache de teste passaram no validador oficial.
- Gerador de quadros próprio, opcional: cerca de 1 ms de placa e 36 MB em 1080p. Desligado, não usa nada.

### Shaders sem engasgo
- Tudo é compilado antes, na janela do lançador, com o jogo fechado, inclusive as combinações vistas nas suas partidas.
- Cache próprio, que o driver não descarta: cerca de 295 MB, contra 7,1 GB do caminho antigo.
- Quando algo muda, só é recompilado o que ficou diferente. Se a preparação parar, ela retoma sozinha.

### Memória de vídeo
- O que a CPU escreve vai direto para a VRAM, com Resizable BAR.
- Cache de texturas proporcional à VRAM da placa e texturas compactadas em blocos menores.
- Reservas de geometria e de ray tracing reduzidas ao que o jogo usa.
- Em avaliação: imagens de desenho dividindo a mesma memória, como no console, e ray tracing reservando só o necessário (cerca de 900 MB a menos na cena de teste).

### CPU
- Cópias gravadas em Vulkan, em lote: 8 mil delas caíram de 2,0 a 2,9 ms para cerca de 0,5 ms no teste isolado.
- Prioridade para as threads que seguram o quadro, sem senha de administrador.
- Dados de objetos escritos direto no destino, sem cópia intermediária.

### Estabilidade
- Corrigida uma perda de dados do Proton ao trocar blocos de memória, a causa mais provável das quedas no carregamento.
- Corrigida uma disputa entre threads na abertura do jogo.
- A abertura não fica mais presa por tanto tempo quando o servidor da Steam não responde.
- Registro detalhado de engasgos, quedas e uso de memória.

### Simplicidade
- Lançador nativo em Rust, com cerca de 6 MB, no lugar da interface web: perfil Series S ou X, Jogar, Preparar shaders e poucas opções.
- Fora do código: DLSS, FSR, XeSS, Reflex, nitidez, menus e atalhos antigos. São mais de 45 mil linhas a menos.
- Medidor MangoHud opcional, só carregado quando ligado (Shift direito + F12), e aviso quando o Resizable BAR está desligado.

## Resultados

Medidos em um i5-12400F com RTX 5060 Ti de 16 GB, perfil Series S, no Ubuntu.

**Efeito de mudanças isoladas**

| Mudança | Antes | Depois |
|---|---|---|
| Cache de shaders ampliado, mesma cena | 37 FPS, 1% low 10 FPS | 41 FPS, 1% low 14 FPS |
| Dados da CPU direto na VRAM, mesma cena | 35,8 FPS | 39,0 FPS |
| Prioridade das threads, variação entre quadros | 4,1 ms | 3,4 ms |

**Do começo até aqui**, em sessões de jogo com quantidade de objetos parecida:

| Objetos por quadro | 1ª sessão medida (22/12) | Sessão de 37 min (23/12) |
|---|---|---|
| 3.500 a 5.500 | 36,5 FPS | 41,0 FPS |
| 5.500 a 8.000 | 27,4 FPS | 33,3 FPS |
| 8.000 ou mais (até 11.000 na segunda) | 23,1 FPS | 29,0 FPS |

Os lugares visitados não eram os mesmos, então essa segunda tabela mostra a tendência, não uma medida exata. A troca do DirectX pelo Vulkan, sozinha, deixou o FPS praticamente igual. O que ela trouxe foi o controle do caminho até a placa, que permitiu parte dos ganhos acima. Na sessão de 37 minutos não houve queda, e 7 dos 8 engasgos foram nos primeiros 40 segundos.

**Testado e descartado**, por não ajudar ou não compensar: huge pages, ntsync, descompressão na placa, texturas de endereço fixo, geometria sob demanda, envio por uma segunda thread, leitura antecipada e dados compactos por objeto.

## Partes

| Pasta | O que é |
|---|---|
| `lancador` | Lançador em Rust: perfil do console, Jogar, Preparar shaders, medidor e gerador de quadros |
| `vodka` | Camada de compatibilidade, modificada a partir do [vodka](https://github.com/skuza-oss/vodka) |
| `larp-d3d` | As chamadas gráficas da camada, atendidas direto em Vulkan |
| `larp-vk` | Base Vulkan: memória, imagens, filas, gerador de quadros |
| `dxil-spirv` | Conversor de shaders, referência ao [projeto original](https://github.com/HansKristian-Work/dxil-spirv) |
| `ferramentas` | Scripts de compilação e de medição |
| `sonda-vulkan`, `sonda-esparsa` | Provas pequenas usadas para decidir o caminho |

## Compilar

Precisa de Rust (as versões estão em `rust-toolchain.toml`), `cargo-xwin`, `clang-cl`/`lld-link`, `cmake`, DXC com assinatura (`dxc` no `PATH`) e, para jogar, `umu-launcher` com um Proton GE. O `cargo-xwin` baixa partes do SDK da Microsoft: leia e aceite a licença deles.

```bash
git clone --recurse-submodules https://github.com/pedroinbezerra/cachaca.git
```

```bash
cd cachaca && ferramentas/conversor.sh
```

```bash
cd vodka && XWIN_ACCEPT_LICENSE=1 RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=+crt-static" cargo xwin build --release --target x86_64-pc-windows-msvc -p larp
```

```bash
cd lancador && cargo build --release
```

## Limites conhecidos

- Desenvolvido e testado só em Ubuntu com uma placa NVIDIA. Há caminhos para AMD e Intel, ainda sem teste.
- A VRAM média ficou em 9,3 GB numa placa de 16 GB. Simulando os ajustes para 8 GB, a cena de teste coube em 5,8 GB, mas nenhuma placa de 8 GB foi testada.
- Em lugares muito cheios o FPS ainda cai para perto de 25.
- As quedas antigas eram ocasionais: faltam mais horas de jogo para dizer que acabaram.

## Licença e origem

GPL-3.0-or-later, como o vodka; veja `LICENSE`. A pasta `vodka` parte do commit `da4549a766325faecbd58d7c0b830b1614d2b44b` (19/12/2026) e foi modificada a partir de 21/12/2026: motor Vulkan próprio, menos uso de memória, correções de queda e remoção de menus, DLSS, FSR, XeSS, Reflex e nitidez. O histórico e os autores originais estão no repositório deles. `dxil-spirv` e os itens em `vodka/third-party` seguem as próprias licenças.
