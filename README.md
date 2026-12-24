# Cachaça

Lançador e camada de compatibilidade para rodar, no Linux, a **sua própria cópia** de um jogo de Xbox Series. O objetivo é deixar de perder desempenho por falta de otimização: leve, simples e direto em Vulkan.

**Este repositório não contém o jogo** nem ajuda a obtê-lo. Você precisa dos arquivos extraídos do seu console.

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

## Estado

Desenvolvido e testado só em Ubuntu com uma placa NVIDIA. Há caminhos para AMD e Intel, mas ainda sem teste.

## Licença e origem

GPL-3.0-or-later, como o vodka; veja `LICENSE`. A pasta `vodka` parte do commit `da4549a766325faecbd58d7c0b830b1614d2b44b` (19/12/2026) e foi modificada a partir de 21/12/2026: motor Vulkan próprio, menos uso de memória, correções de queda e remoção de menus, DLSS, FSR, XeSS, Reflex e nitidez. O histórico e os autores originais estão no repositório deles. `dxil-spirv` e os itens em `vodka/third-party` seguem as próprias licenças.
