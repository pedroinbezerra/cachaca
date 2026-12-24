//! O que todo objeto tem: dados do jogo presos a ele, e o dispositivo.
use std::ffi::c_void;
use std::sync::Mutex;
use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY, E_POINTER};
use windows::Win32::Graphics::{Direct3D::*, Dxgi::*};
use windows::core::{GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

/// Um valor que as threads podem trocar entre si.
pub struct Livre<T>(pub T);
// SAFETY: os objetos daqui são de qualquer thread, como os do jogo esperam.
unsafe impl<T> Send for Livre<T> {}
// SAFETY: a mesma.
unsafe impl<T> Sync for Livre<T> {}

enum Dado {
    Bytes(Box<[u8]>),
    /// Solto junto com o objeto.
    Interface(IUnknown),
}
/// O último campo de cada objeto: sai depois do que a placa guardava dele.
#[derive(Default)]
pub struct Presos(Mutex<Vec<(GUID, Dado)>>);

impl Presos {
    fn troca(&self, g: *const GUID, d: Option<Dado>) -> Result<()> {
        if g.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: não nulo, do jogo.
        let g = unsafe { *g };
        let mut v = self.0.lock().unwrap();
        // O antigo sai com a tranca solta: a interface pode chamar de volta.
        let _antigo = v.iter().position(|x| x.0 == g).map(|i| v.swap_remove(i));
        v.extend(d.map(|d| (g, d)));
        drop(v);
        Ok(())
    }
    pub fn bytes(&self, g: *const GUID, n: u32, p: *const c_void) -> Result<()> {
        // SAFETY: `n` bytes do jogo.
        self.troca(g, (!p.is_null()).then(|| Dado::Bytes(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n as usize) }.into())))
    }
    pub fn interface(&self, g: *const GUID, i: Ref<IUnknown>) -> Result<()> {
        self.troca(g, i.cloned().map(Dado::Interface))
    }
    pub fn le(&self, g: *const GUID, n: *mut u32, p: *mut c_void) -> Result<()> {
        if g.is_null() || n.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let v = self.0.lock().unwrap();
        // SAFETY: ponteiros do jogo, com `n` bytes de espaço.
        unsafe {
            let Some((_, d)) = v.iter().find(|x| x.0 == *g) else {
                *n = 0;
                return Err(DXGI_ERROR_NOT_FOUND.into());
            };
            let quer = match d {
                Dado::Bytes(b) => b.len(),
                Dado::Interface(_) => size_of::<usize>(),
            };
            let cabe = std::mem::replace(&mut *n, quer as u32) as usize;
            if p.is_null() {
                return Ok(());
            }
            if cabe < quer {
                return Err(DXGI_ERROR_MORE_DATA.into());
            }
            match d {
                Dado::Bytes(b) => p.cast::<u8>().copy_from_nonoverlapping(b.as_ptr(), quer),
                Dado::Interface(i) => p.cast::<*mut c_void>().write_unaligned(i.clone().into_raw()),
            }
        }
        Ok(())
    }
}

/// Entrega `o` no formato pedido por `riid`.
/// # Safety
/// `para`, se não nulo, aceita um ponteiro.
pub unsafe fn entrega(o: &impl Interface, riid: *const GUID, para: *mut *mut c_void) -> Result<()> {
    if riid.is_null() {
        return Err(E_POINTER.into());
    }
    if para.is_null() {
        // S_FALSE no original: só pergunta se seria possível.
        return Ok(());
    }
    // SAFETY: a de quem chama.
    unsafe { o.query(riid, para).ok() }
}

pub fn erro(e: impl std::fmt::Display) -> windows::core::Error {
    windows::core::Error::new(E_INVALIDARG, e.to_string())
}
pub fn erro_vk(e: ash::vk::Result) -> windows::core::Error {
    use ash::vk::Result as V;
    let h: HRESULT = match e {
        V::ERROR_OUT_OF_DEVICE_MEMORY | V::ERROR_OUT_OF_HOST_MEMORY | V::ERROR_TOO_MANY_OBJECTS | V::ERROR_FRAGMENTATION => E_OUTOFMEMORY,
        V::ERROR_DEVICE_LOST => DXGI_ERROR_DEVICE_REMOVED,
        _ => E_INVALIDARG,
    };
    windows::core::Error::new(h, format!("{e:?}"))
}
/// Os erros do larp-vk: os da placa com o código certo.
pub fn erro_r(e: Box<dyn std::error::Error>) -> windows::core::Error {
    match e.downcast_ref::<ash::vk::Result>() {
        Some(&v) => erro_vk(v),
        None => erro(e),
    }
}

/// As partes que se repetem em todo filho do dispositivo. O campo dos dados do
/// jogo chama-se `presos`.
macro_rules! filho {
    ($t:ident $(, $mais:ident)*) => {
        impl ID3D12Object_Impl for $t {
            fn GetPrivateData(&self, g: *const GUID, n: *mut u32, p: *mut c_void) -> Result<()> {
                self.presos.le(g, n, p)
            }
            fn SetPrivateData(&self, g: *const GUID, n: u32, p: *const c_void) -> Result<()> {
                self.presos.bytes(g, n, p)
            }
            fn SetPrivateDataInterface(&self, g: *const GUID, i: Ref<IUnknown>) -> Result<()> {
                self.presos.interface(g, i)
            }
            // Os nomes só servem a depuradores: não ocupam memória.
            fn SetName(&self, _nome: &PCWSTR) -> Result<()> {
                Ok(())
            }
        }
        impl ID3D12DeviceChild_Impl for $t {
            fn GetDevice(&self, riid: *const GUID, para: *mut *mut c_void) -> Result<()> {
                // SAFETY: o ponteiro é do jogo.
                unsafe { $crate::criador::objeto::entrega($crate::criador::dispositivo(), riid, para) }
            }
        }
        $(impl $mais for $t {})*
    };
}
pub(crate) use filho;

#[implement(ID3DBlob)]
pub struct Bytes(pub Vec<u8>);
impl ID3DBlob_Impl for Bytes_Impl {
    fn GetBufferPointer(&self) -> *mut c_void {
        self.0.as_ptr().cast_mut().cast()
    }
    fn GetBufferSize(&self) -> usize {
        self.0.len()
    }
}
