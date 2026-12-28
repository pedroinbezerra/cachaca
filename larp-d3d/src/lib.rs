//! As interfaces que o larp-gpu usa, implementadas direto em Vulkan (larp-vk).
//! `criador` cria os objetos (metade A); `lista` e `tela` gravam, enviam e
//! mostram (metade B).
#![cfg(windows)]
pub mod comum;
pub mod criador;
pub mod gerador;
pub mod lista;
pub mod tela;

pub use larp_vk::shader::VERSAO as VERSAO_DA_CONVERSAO;
pub use larp_vk::dlss;

/// Liga o DLSS à placa que já está em uso.
pub fn prepara_dlss() -> Result<(), String> {
    // SAFETY: a placa vive com o processo.
    unsafe { dlss::prepara(&comum::placa().base) }
}
