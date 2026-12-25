//! Finds what holds the frame (`VODKA_ALTERNAR=1`): every few seconds one
//! stage is made slower by a known amount, with an unchanged stretch between
//! two of them, and a line gives the frame times of each. A stage whose delay
//! the frame takes on is worth making faster; one whose delay disappears
//! runs beside something longer.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// [`DELAY`] a frame on the thread that submits (`crate::queue`).
const SUBMIT: u16 = 1;
/// Every translated chunk takes [`SLOWER`] of its time more, on the CPU.
const TRANSLATE: u16 = 2;
/// About [`DELAY`] a frame on the card, with nothing beside it.
const CARD: u16 = 3;
const ORDER: [u16; 6] = [0, SUBMIT, 0, TRANSLATE, 0, CARD];
/// Bytes the CPU sends go into the card's memory, mapped
/// (`crate::staging`), in place of the PC's.
const VRAM: u16 = 32;
/// The order of `VODKA_ALTERNAR=3`.
const ORDER_VRAM: [u16; 6] = [0, VRAM, 0, VRAM, 0, VRAM];
/// The title's submissions are prepared and sent by a thread of ours
/// (`crate::submitahead`).
const HANDED: u16 = 64;
/// Submissions are sent in smaller groups, with more of them on the way
/// (`crate::host::sendprep`).
const EAGER: u16 = 128;
/// The order of `VODKA_ALTERNAR=4`.
const ORDER_SENDS: [u16; 6] = [0, HANDED, 0, EAGER, 0, HANDED];
/// Buffer copies are recorded in Vulkan (`crate::vk::Copies`).
const VK_COPIES: u16 = 256;
/// The order of `VODKA_ALTERNAR=5`.
const ORDER_COPIES: [u16; 6] = [0, VK_COPIES, 0, VK_COPIES, 0, VK_COPIES];
/// A submission's own work goes out together: one list, one place for the
/// mappings, texture copies in one command, the heap on a second thread, new
/// textures past the other queue's wait (`crate::host`).
const TOGETHER: u16 = 512;
/// The order of `VODKA_ALTERNAR=6`.
const ORDER_TOGETHER: [u16; 6] = [0, TOGETHER, 0, TOGETHER, 0, TOGETHER];
/// An object's blocks that are empty, and written so before, are not written
/// again (`crate::shadow`'s `objdirect`).
const SKIP_EMPTY: u16 = 1024;
/// The order of `VODKA_ALTERNAR=7`.
const ORDER_EMPTY: [u16; 6] = [0, SKIP_EMPTY, 0, SKIP_EMPTY, 0, SKIP_EMPTY];
/// The views a list named are remembered in more places (`crate::draw`'s
/// `StagedMemo`).
const WIDE_MEMO: u16 = 2048;
/// The order of `VODKA_ALTERNAR=8`.
const ORDER_MEMO: [u16; 6] = [0, WIDE_MEMO, 0, WIDE_MEMO, 0, WIDE_MEMO];
/// A use of a view the title placed in a texture's memory stands for the
/// list, as any other texture view's does (`crate::draw`'s `readable`).
const PLACED: u16 = 4096;
/// The order of `VODKA_ALTERNAR=9`: with the wider memo, as they work together.
const ORDER_PLACED: [u16; 6] = [0, PLACED | WIDE_MEMO, 0, PLACED | WIDE_MEMO, 0, PLACED | WIDE_MEMO];
/// A texture written in a list ends what the list knows of its own views
/// only (`crate::draw`'s `Seen`).
const ONE: u16 = 8192;
/// The order of `VODKA_ALTERNAR=10`.
const ORDER_ONE: [u16; 6] = [0, ONE, 0, ONE, 0, ONE];
const DELAY: Duration = Duration::from_millis(4);
const SLOWER: f64 = 0.4;
const STRETCH: Duration = Duration::from_secs(6);
/// Left out after each change: frames begun under the setting before.
const SETTLE: Duration = Duration::from_secs(1);

pub(crate) const DELAY_VK: &[u8] = include_bytes!("../shaders/vk/delay.spv");
pub(crate) const DELAY_PUSH: u32 = 16;
/// Steps of the shader that take about [`DELAY`]
/// (`the_card_is_held_about_as_long_as_asked`).
pub(crate) const CARD_STEPS: u32 = 434_000;

static NOW: AtomicU16 = AtomicU16::new(0);
/// Frames shown, from 1.
static FRAME: AtomicU64 = AtomicU64::new(1);
/// The delays put in, and the time they took on the CPU.
static PUT: AtomicU64 = AtomicU64::new(0);
static PUT_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VODKA_ALTERNAR").is_ok_and(|v| matches!(v.trim(), "1" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "10")))
}

fn order() -> &'static [u16; 6] {
    static CHOSEN: OnceLock<&[u16; 6]> = OnceLock::new();
    CHOSEN.get_or_init(|| match std::env::var("VODKA_ALTERNAR").as_deref().map(str::trim) {
        Ok("3") => &ORDER_VRAM,
        Ok("4") => &ORDER_SENDS,
        Ok("5") => &ORDER_COPIES,
        Ok("6") => &ORDER_TOGETHER,
        Ok("7") => &ORDER_EMPTY,
        Ok("8") => &ORDER_MEMO,
        Ok("9") => &ORDER_PLACED,
        Ok("10") => &ORDER_ONE,
        _ => &ORDER,
    })
}

/// `VODKA_ENVIO_VRAM=1` turns it on for good.
#[inline]
pub(crate) fn sends_in_vram() -> bool {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    NOW.load(Relaxed) & VRAM != 0
        || *ALWAYS.get_or_init(|| std::env::var("VODKA_ENVIO_VRAM").is_ok_and(|v| v.trim() == "1"))
}

/// `VODKA_VK_COPIAS=1` turns it on for good.
#[inline]
pub(crate) fn copies_in_vulkan() -> bool {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    NOW.load(Relaxed) & VK_COPIES != 0
        || *ALWAYS.get_or_init(|| std::env::var("VODKA_VK_COPIAS").is_ok_and(|v| v.trim() == "1"))
}

/// Always, but in the unchanged stretches of `VODKA_ALTERNAR=6`.
#[inline]
pub(crate) fn sends_together() -> bool {
    static COMPARED: OnceLock<bool> = OnceLock::new();
    NOW.load(Relaxed) & TOGETHER != 0
        || !*COMPARED.get_or_init(|| std::env::var("VODKA_ALTERNAR").is_ok_and(|v| v.trim() == "6"))
}

/// Always, but with `VODKA_PULA_VAZIOS=0` and in the unchanged stretches of
/// `VODKA_ALTERNAR=7`.
#[inline]
pub(crate) fn skips_empty() -> bool {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    NOW.load(Relaxed) & SKIP_EMPTY != 0
        || *ALWAYS.get_or_init(|| {
            let is = |name, value| std::env::var(name).is_ok_and(|v: String| v.trim() == value);
            !is("VODKA_ALTERNAR", "7") && !is("VODKA_PULA_VAZIOS", "0")
        })
}

/// Always, but with `VODKA_ATALHO_LARGO=0` and in the unchanged stretches of
/// `VODKA_ALTERNAR=8`.
#[inline]
pub(crate) fn wide_memo() -> bool {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    NOW.load(Relaxed) & WIDE_MEMO != 0
        || *ALWAYS.get_or_init(|| {
            let is = |name, value| std::env::var(name).is_ok_and(|v: String| v.trim() == value);
            !is("VODKA_ALTERNAR", "8") && !is("VODKA_ALTERNAR", "9") && !is("VODKA_ATALHO_LARGO", "0")
        })
}

/// Always, but with `VODKA_TEXTURA_FIRME=0` and in the unchanged stretches of
/// `VODKA_ALTERNAR=9`.
#[inline]
pub(crate) fn remembers_placed() -> bool {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    NOW.load(Relaxed) & PLACED != 0
        || *ALWAYS.get_or_init(|| {
            let is = |name, value| std::env::var(name).is_ok_and(|v: String| v.trim() == value);
            !is("VODKA_ALTERNAR", "9") && !is("VODKA_TEXTURA_FIRME", "0")
        })
}

/// Always, but with `VODKA_ESQUECE_UMA=0` and in the unchanged stretches of
/// `VODKA_ALTERNAR=10`.
#[inline]
pub(crate) fn forgets_one() -> bool {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    NOW.load(Relaxed) & ONE != 0
        || *ALWAYS.get_or_init(|| {
            let is = |name, value| std::env::var(name).is_ok_and(|v: String| v.trim() == value);
            !is("VODKA_ALTERNAR", "10") && !is("VODKA_ESQUECE_UMA", "0")
        })
}

#[inline(always)]
pub(crate) fn hands_over() -> bool {
    NOW.load(Relaxed) & HANDED != 0
}

#[inline(always)]
pub(crate) fn sends_eagerly() -> bool {
    NOW.load(Relaxed) & EAGER != 0
}

/// True once a frame while `mode` is on.
fn due(mode: u16, last: &AtomicU64) -> bool {
    let frame = FRAME.load(Relaxed);
    NOW.load(Relaxed) == mode && last.swap(frame, Relaxed) != frame
}

fn spin(time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        std::hint::spin_loop();
    }
    PUT.fetch_add(1, Relaxed);
    PUT_NS.fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
}

/// The title submits lists.
pub(crate) fn submits() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    if due(SUBMIT, &LAST) {
        spin(DELAY);
    }
}

pub(crate) fn translation_begins() -> Option<Instant> {
    (NOW.load(Relaxed) == TRANSLATE).then(Instant::now)
}

pub(crate) fn translated(began: Option<Instant>) {
    if let Some(began) = began {
        spin(began.elapsed().mul_f64(SLOWER));
    }
}

/// Whether the card is to be held now.
pub(crate) fn holds_card() -> bool {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let due = due(CARD, &LAST);
    PUT.fetch_add(u64::from(due), Relaxed);
    due
}

pub(crate) fn delay_push(address: u64, steps: u32) -> [u8; DELAY_PUSH as usize] {
    let mut push = [0; DELAY_PUSH as usize];
    push[..8].copy_from_slice(&address.to_le_bytes());
    push[8..12].copy_from_slice(&steps.to_le_bytes());
    push
}

pub(crate) struct Stretch {
    began: Instant,
    step: usize,
    times: Vec<u32>,
    draws: u64,
    thin_us: u64,
}

impl Stretch {
    pub(crate) fn new(now: Instant) -> Self {
        Stretch { began: now, step: 0, times: Vec::new(), draws: 0, thin_us: 0 }
    }

    /// A frame shown at `now`, `dt_us` after the one before.
    pub(crate) fn frame(&mut self, now: Instant, dt_us: u32, draws: u64, thin_us: u64) {
        FRAME.fetch_add(1, Relaxed);
        let age = now - self.began;
        if age < SETTLE {
            PUT.store(0, Relaxed);
            PUT_NS.store(0, Relaxed);
            return;
        }
        self.times.push(dt_us);
        self.draws += draws;
        self.thin_us += thin_us;
        if age < STRETCH {
            return;
        }
        let n = self.times.len() as f64;
        let mean = self.times.iter().map(|&t| f64::from(t)).sum::<f64>() / n / 1e3;
        self.times.sort_unstable();
        let median = f64::from(self.times[self.times.len() / 2]) / 1e3;
        tracing::info!(
            slowed = match order()[self.step] {
                SUBMIT => "submit",
                TRANSLATE => "translate",
                CARD => "card",
                0 => "nothing",
                VRAM => "vram",
                HANDED => "handed",
                EAGER => "eager",
                VK_COPIES => "vk_copies",
                TOGETHER => "together",
                SKIP_EMPTY => "skip_empty",
                WIDE_MEMO => "wide_memo",
                ONE => "one_texture",
                // `ORDER_PLACED` sets two bits.
                _ => "placed",
            },
            frames = self.times.len(),
            mean_ms = format_args!("{mean:.2}"),
            median_ms = format_args!("{median:.2}"),
            thin_ms = format_args!("{:.2}", self.thin_us as f64 / n / 1e3),
            draws = format_args!("{:.0}", self.draws as f64 / n),
            delays = format_args!("{:.2}", PUT.swap(0, Relaxed) as f64 / n),
            delay_ms = format_args!("{:.2}", PUT_NS.swap(0, Relaxed) as f64 / n / 1e6),
            "alternar: stretch"
        );
        self.step = (self.step + 1) % ORDER.len();
        NOW.store(order()[self.step], Relaxed);
        (self.began, self.draws, self.thin_us) = (now, 0, 0);
        self.times.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_stage_is_slowed_once_a_frame_between_unchanged_stretches() {
        let start = Instant::now();
        let mut s = Stretch::new(start);
        let mut seen = vec![0];
        let last = AtomicU64::new(0);
        assert!(!due(SUBMIT, &last));
        for i in 1..=6 * 6 * 20u64 {
            s.frame(start + Duration::from_millis(i * 50), 50_000, 10, 1_000);
            let now = NOW.load(Relaxed);
            if now == SUBMIT {
                assert!(due(SUBMIT, &last));
            }
            assert!(!due(SUBMIT, &last));
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        }
        NOW.store(0, Relaxed);
        assert_eq!(seen, [0, 1, 0, 2, 0, 3, 0]);
    }

    /// Measures [`CARD_STEPS`] on this card: run it alone, in Proton.
    #[test]
    #[ignore = "needs a card and vkd3d-proton"]
    fn the_card_is_held_about_as_long_as_asked() {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
        use windows::core::Interface;

        // SAFETY: each object lives until the fence says the card is done.
        unsafe {
            let mut device = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).expect("D3D12 device");
            let device: ID3D12Device = device.expect("D3D12 device");
            let pass = crate::vk::Pass::new(&device, DELAY_VK, DELAY_PUSH).expect("Vulkan pass");
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .expect("queue");
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("fence");
            let event = CreateEventW(None, false, false, None).expect("event");
            let mut mark = 0;
            let mut run = |steps: u32| {
                let allocator: ID3D12CommandAllocator =
                    device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("allocator");
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).expect("list");
                {
                    let commands = pass.begin(&list);
                    commands.alone(&pass, &delay_push(0, steps));
                }
                list.Close().expect("closed");
                let start = Instant::now();
                queue.ExecuteCommandLists(&[Some(list.cast().expect("list"))]);
                mark += 1;
                queue.Signal(&fence, mark).expect("signal");
                fence.SetEventOnCompletion(mark, event).expect("event");
                WaitForSingleObject(event, INFINITE);
                start.elapsed().as_secs_f64() * 1e3
            };
            // Full clocks first: a card at rest is far slower.
            for _ in 0..200 {
                run(CARD_STEPS);
            }
            let mut middle = |steps| {
                let mut times: Vec<f64> = (0..41).map(|_| run(steps)).collect();
                times.sort_by(f64::total_cmp);
                times[20]
            };
            let (none, half, whole) = (middle(0), middle(CARD_STEPS / 2), middle(CARD_STEPS));
            println!("card: empty {none:.3} ms, half {half:.3} ms, whole {whole:.3} ms");
            CloseHandle(event).expect("event closed");
            let held = whole - none;
            let asked = DELAY.as_secs_f64() * 1e3;
            assert!((held - asked).abs() < asked * 0.25, "held {held:.3} ms, asked {asked} ms");
        }
    }
}
