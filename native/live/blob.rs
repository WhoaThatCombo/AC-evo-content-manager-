#![no_std]
#![no_main]
#![allow(static_mut_refs, function_casts_as_integer, suspicious_runtime_symbol_definitions)]
#[path = "live.rs"]
mod live;
use core::arch::{asm, global_asm};
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
#[no_mangle]
unsafe extern "C" fn memcpy(d: *mut u8, s: *const u8, n: usize) -> *mut u8 {
    asm!("rep movsb", inout("rcx") n => _, inout("rdi") d => _, inout("rsi") s => _, options(nostack, preserves_flags));
    d
}
#[no_mangle]
unsafe extern "C" fn memset(d: *mut u8, v: i32, n: usize) -> *mut u8 {
    asm!("rep stosb", inout("rcx") n => _, inout("rdi") d => _, in("al") v as u8, options(nostack, preserves_flags));
    d
}
// try_call(f, a, b, c, d, out): calls f(a, b, c, d), *out = what it returns, and returns 1; 0 when a C++ exception comes out of it
global_asm!(
    ".globl try_call",
    ".seh_proc try_call",
    "try_call:",
    "push rbx",
    ".seh_pushreg rbx",
    "sub rsp, 0x20",
    ".seh_stackalloc 0x20",
    ".seh_handler try_handler, @except",
    ".seh_endprologue",
    "mov rbx, [rsp + 0x58]",
    "mov rax, rcx",
    "mov rcx, rdx",
    "mov rdx, r8",
    "mov r8, r9",
    "mov r9, [rsp + 0x50]",
    "call rax",
    "mov [rbx], rax",
    "mov eax, 1",
    "jmp 2f",
    ".globl try_caught",
    "try_caught:",
    "xor eax, eax",
    "2:",
    "add rsp, 0x20",
    "pop rbx",
    "ret",
    ".seh_endproc"
);
extern "C" {
    fn try_caught();
}
/// Windows asks here when an exception passes try_call: only the game's own C++ ones are taken.
#[no_mangle]
unsafe extern "C" fn try_handler(rec: *const u32, frame: usize, ctx: usize, disp: *const usize) -> i32 {
    if *rec.add(1) & 0x66 == 0 && *rec == 0xe06d7363 {
        let u = UNWIND();
        core::mem::transmute::<usize, extern "C" fn(usize, usize, usize, usize, usize, usize)>(u)(
            frame,
            try_caught as usize,
            rec as usize,
            0,
            ctx,
            *disp.add(8),
        );
    }
    1 // go on searching
}
#[allow(non_snake_case)]
unsafe fn UNWIND() -> usize {
    let s = state();
    let w = (*s).work;
    (*w).k[13]
}
// what startpatch.rs fills in: the address of `home` and of the state, as the exe is on disk, and live::At
global_asm!(".globl home", ".balign 8", "home:", ".quad 0x1122334455667788", ".fill 22, 8, 0x5a");
extern "C" {
    fn home();
}
unsafe fn slide() -> usize {
    let h = home as usize as *const usize;
    (h as usize).wrapping_sub(core::ptr::read_volatile(h))
}
unsafe fn state() -> *mut live::State {
    core::ptr::read_volatile((home as usize as *const usize).add(1)).wrapping_add(slide()) as *mut live::State
}
#[no_mangle]
unsafe extern "C" fn frame(client: usize) {
    let s = state();
    (*s).slide = slide();
    (*s).at = (home as usize as *const usize).add(2) as *const live::At;
    live::tick(client, s)
}
