//! Proc-macros that register Rust functions as replacements of guest functions, and the
//! record views of `rl_mem::view!` (documented there).
//!
//! `#[port(0xADDR, abi = "...")]` on a `fn(ctx: &mut Ctx, args...) -> ...` keeps the function
//! (callable by the same name, see `frame` below) and adds, next to it, a wrapper `fn(&mut Ctx, &mut Regs)` that reads the arguments from
//! the guest registers and stack, calls it and writes its outputs back, plus an entry in the
//! link-time registry `rl_game::port::PORTS`. The generated code names everything through
//! `::rl_game::port`, so the attribute is meant for `rl-game` (and its tests and those of
//! `rl-hybrid`).
//!
//! # The `abi` string
//!
//! `inputs -> outputs`, both comma-separated lists, either may be empty (`"-> eax"`, `"eax ->"`).
//!
//! * An input is `loc`, `loc=name` or `loc=name:type`, one per Rust argument after the `Ctx`, in
//!   order. `loc` is a 32-bit register (`eax ebx ecx edx esi edi ebp`) or `stackN`, the N-th
//!   4-byte slot above the return address (`[esp+4+4N]` at entry). A `name` or `type`, when
//!   given, must match the Rust parameter; the value is converted with `rl_game::port::FromReg`
//!   (truncating, like reading `al` or `ax`). A stack slot is read only as wide as the type
//!   (`stack0=clan:u8` reads one byte, as `mov al, [esp+4]` does).
//! * An output is a 32-bit register, a low part (`al bl cl dl ax bx cx dx si di bp`: only those
//!   bits change), `edx:eax` (a 64-bit value) or `flags` (the status bits CF PF AF ZF SF OF;
//!   the others are kept). One output: the Rust function returns that value. Several: it
//!   returns a tuple in the same order. None: it returns `()`. Values are converted with
//!   `rl_game::port::IntoReg` (`i8`/`i16` sign-extend, unsigned types zero-extend).
//! * Registers that are not outputs keep their values. A register the original leaves changed
//!   must therefore be listed as an output (`docs/HYBRID.md` §3).
//! * x87 stack values: an input `stN` (`st0=x:F80`) is ST(N) at entry, converted with
//!   `rl_game::port::FromSt` (`F80` exact, `f64` rounded to nearest). The `stN` inputs must be
//!   `st0` up to some `st(k-1)`, each once; the wrapper pops those k registers before calling the
//!   function. An output `stN` is pushed after it returns (converted with `rl_game::port::IntoSt`),
//!   highest N first, so that it ends up in ST(N); the outputs must also be `st0`..`st(m-1)`. A
//!   helper that replaces ST(0) is `st0=x:F80 -> st0`. The control word, the other registers and
//!   the status word (but TOP) are untouched. Ports that need more (condition codes, a stack
//!   depth that depends on the path) use `Ctx::fpu` / `Ctx::set_fpu` directly.
//!
//! Other arguments:
//!
//! * `pop = N`: bytes of stack arguments the callee removes (`ret N`). Defaults to 4 per
//!   `stackN` input, which is the Watcom convention; give `pop = 0` for caller-cleanup.
//! * `frame = N`: bytes of the original's frame (saved registers and locals, not the return
//!   address); the port's calls go below it (`Ctx::frame`). Default 0.
//! * The function itself becomes `__port_impl_<name>`; `<name>` is its direct entry, which
//!   pushes the `stackN` arguments and reserves the return address as a guest `call` does
//!   (nothing for a port with `pop` above its `stackN` inputs: it reads its stack slots where its
//!   callers wrote them). `__port_entry_<name>` is the port entered with both already on the
//!   stack: the hook's wrapper uses it, and so does a port that tail-jumps into this one.
//! * `check = EXPR`: a `u32` that must equal `rl_game::port::guard` of the first
//!   `rl_game::port::GUARD_LEN` bytes at the address, or the hook is not installed (a different
//!   executable, or code patched there).
//! * `clobbers = "ebx, eflags"`: registers the original leaves changed that no caller reads
//!   (the inventory's `clobbers` column; `eflags` for the status flags, which no caller reads
//!   after a call, `docs/HYBRID.md` §3) and that the port does not reproduce. The wrapper leaves
//!   them as they were at entry and the difftest does not compare them.
//! * `resumable` (no value): the port may reach a yield point (`docs/HYBRID.md` §7). It takes
//!   `ctx: &mut Resumable` instead of `&mut Ctx`, and the machine runs it on a coroutine.

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::{Expr, FnArg, ItemFn, LitInt, LitStr, Pat, ReturnType, Token, Type};

mod view;

/// Declares a record view over guest memory. Use it as `rl_mem::view!`, which documents it.
#[proc_macro]
pub fn view(item: TokenStream) -> TokenStream {
    view::expand(syn::parse_macro_input!(item as view::View)).into()
}

struct Args {
    addr: LitInt,
    abi: Option<LitStr>,
    pop: Option<LitInt>,
    check: Option<Expr>,
    clobbers: Option<LitStr>,
    frame: Option<LitInt>,
    resumable: bool,
}

impl Parse for Args {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let addr: LitInt = input.parse()?;
        let mut args = Args { addr, abi: None, pop: None, check: None, clobbers: None, frame: None, resumable: false };
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let key: syn::Ident = input.parse()?;
            if key == "resumable" {
                args.resumable = true;
                continue;
            }
            input.parse::<Token![=]>()?;
            match key.to_string().as_str() {
                "abi" => args.abi = Some(input.parse()?),
                "pop" => args.pop = Some(input.parse()?),
                "check" => args.check = Some(input.parse()?),
                "clobbers" => args.clobbers = Some(input.parse()?),
                "frame" => args.frame = Some(input.parse()?),
                k => return Err(syn::Error::new(key.span(), format!("unknown port argument `{k}`"))),
            }
        }
        Ok(args)
    }
}

enum In {
    Reg(&'static str),
    Stack(u32),
    St(u32),
}

struct Input {
    loc: In,
    name: Option<String>,
    ty: Option<String>,
}

enum Out {
    /// Register field and mask of the bits written.
    Reg(&'static str, u32),
    Wide,
    Flags,
    St(u32),
}

const REGS: [&str; 7] = ["eax", "ebx", "ecx", "edx", "esi", "edi", "ebp"];

fn reg32(s: &str) -> Option<&'static str> {
    REGS.iter().copied().find(|r| *r == s)
}

/// `st0`..`st7`.
fn st(s: &str) -> Option<u32> {
    s.strip_prefix("st").and_then(|n| n.parse().ok()).filter(|n| *n < 8 && s.len() == 3)
}

/// The `stN` indices of a list must be 0..k, each once.
fn check_st(what: &str, mut ns: Vec<u32>) -> Result<(), String> {
    ns.sort_unstable();
    if ns.iter().enumerate().any(|(i, n)| *n != i as u32) {
        return Err(format!("x87 {what} must be st0, st1, ... each once"));
    }
    Ok(())
}

fn parse_out(s: &str) -> Option<Out> {
    if let Some(r) = reg32(s) {
        return Some(Out::Reg(r, 0xffff_ffff));
    }
    if let Some(n) = st(s) {
        return Some(Out::St(n));
    }
    let part = match s {
        "al" => ("eax", 0xff),
        "bl" => ("ebx", 0xff),
        "cl" => ("ecx", 0xff),
        "dl" => ("edx", 0xff),
        "ax" => ("eax", 0xffff),
        "bx" => ("ebx", 0xffff),
        "cx" => ("ecx", 0xffff),
        "dx" => ("edx", 0xffff),
        "si" => ("esi", 0xffff),
        "di" => ("edi", 0xffff),
        "bp" => ("ebp", 0xffff),
        "edx:eax" => return Some(Out::Wide),
        "flags" => return Some(Out::Flags),
        _ => return None,
    };
    Some(Out::Reg(part.0, part.1))
}

fn parse_abi(s: &str) -> Result<(Vec<Input>, Vec<Out>), String> {
    let (ins, outs) = match s.split_once("->") {
        Some((a, b)) => (a, b),
        None => (s, ""),
    };
    let mut inputs = Vec::new();
    for item in ins.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let (loc, rest) = match item.split_once('=') {
            Some((l, r)) => (l.trim(), Some(r.trim())),
            None => (item, None),
        };
        let loc = if let Some(r) = reg32(loc) {
            In::Reg(r)
        } else if let Some(n) = st(loc) {
            In::St(n)
        } else if let Some(n) = loc.strip_prefix("stack").and_then(|n| n.parse().ok()) {
            In::Stack(n)
        } else {
            return Err(format!("unknown input location `{loc}`"));
        };
        let (name, ty) = match rest.map(|r| r.split_once(':').map(|(n, t)| (n, Some(t))).unwrap_or((r, None))) {
            Some((n, t)) => (Some(n.trim().to_string()), t.map(|t| t.replace(' ', ""))),
            None => (None, None),
        };
        inputs.push(Input { loc, name, ty });
    }
    let mut outputs = Vec::new();
    for item in outs.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        outputs.push(parse_out(item).ok_or_else(|| format!("unknown output `{item}`"))?);
    }
    check_st("inputs", inputs.iter().filter_map(|i| if let In::St(n) = i.loc { Some(n) } else { None }).collect())?;
    check_st("outputs", outputs.iter().filter_map(|o| if let Out::St(n) = o { Some(*n) } else { None }).collect())?;
    Ok((inputs, outputs))
}

/// See the crate documentation.
#[proc_macro_attribute]
pub fn port(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = syn::parse_macro_input!(attr as Args);
    let func = syn::parse_macro_input!(item as ItemFn);
    match expand(args, &func) {
        Ok(t) => t.into(),
        Err(e) => {
            let e = e.to_compile_error();
            quote!(#func #e).into()
        }
    }
}

fn expand(args: Args, func: &ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let addr: u32 = args.addr.base10_parse()?;
    let abi_lit = args.abi.unwrap_or_else(|| LitStr::new("", Span::call_site()));
    let abi = abi_lit.value();
    let err = |m: String| syn::Error::new(abi_lit.span(), m);
    let (inputs, outputs) = parse_abi(&abi).map_err(err)?;

    let ident = &func.sig.ident;
    let mut params = func.sig.inputs.iter();
    if !matches!(params.next(), Some(FnArg::Typed(_))) {
        return Err(syn::Error::new_spanned(&func.sig, "a port takes `ctx: &mut Ctx` first"));
    }
    let params: Vec<_> = params.collect();
    if params.len() != inputs.len() {
        return Err(err(format!(
            "abi lists {} inputs, the function takes {} after the Ctx",
            inputs.len(),
            params.len()
        )));
    }

    let mut reads = Vec::new();
    let mut names = Vec::new();
    let mut stack_args = 0u32;
    // (slot, parameter index) of the stack inputs, which a direct call pushes.
    let mut stack_slots = Vec::new();
    for (i, (p, inp)) in params.iter().zip(&inputs).enumerate() {
        let FnArg::Typed(pt) = p else { unreachable!() };
        let ty: &Type = &pt.ty;
        if let (Some(n), Pat::Ident(pi)) = (&inp.name, &*pt.pat)
            && let id = pi.ident.to_string()
            && *n != id.trim_start_matches('_')
            && *n != id
        {
            return Err(err(format!("abi input {i} is `{n}`, the parameter is `{}`", pi.ident)));
        }
        if let Some(t) = &inp.ty {
            let actual = quote!(#ty).to_string().replace(' ', "");
            if *t != actual {
                return Err(err(format!("abi input {i} has type `{t}`, the parameter has `{actual}`")));
            }
        }
        let v = format_ident!("a{}", i);
        let src = match inp.loc {
            In::Reg(r) => {
                let r = format_ident!("{}", r);
                quote!(regs.#r)
            }
            In::Stack(n) => {
                stack_args = stack_args.max(n + 1);
                stack_slots.push((n, i));
                let off = 4 + 4 * n;
                quote!(::rl_game::port::read_stack::<#ty>(&*ctx, regs.esp.wrapping_add(#off)))
            }
            In::St(n) => {
                let n = n as usize;
                reads.push(quote!(let #v: #ty = ::rl_game::port::FromSt::from_st(fpu.st(#n));));
                names.push(v);
                continue;
            }
        };
        reads.push(quote!(let #v: #ty = ::rl_game::port::FromReg::from_reg(#src);));
        names.push(v);
    }
    let st_in = inputs.iter().filter(|i| matches!(i.loc, In::St(_))).count();
    let (fpu_load, fpu_pop) = if st_in == 0 {
        (quote!(), quote!())
    } else {
        (
            quote!(let mut fpu = ctx.fpu();),
            quote! {
                for _ in 0..#st_in {
                    fpu.pop();
                }
                ctx.set_fpu(&fpu);
            },
        )
    };

    let has_ret = !matches!(func.sig.output, ReturnType::Default);
    if outputs.is_empty() && has_ret {
        return Err(err("the function returns a value but the abi lists no output".into()));
    }
    if !outputs.is_empty() && !has_ret {
        return Err(err("the abi lists outputs but the function returns nothing".into()));
    }
    let write = |o: &Out, v: proc_macro2::TokenStream| match o {
        Out::Reg(r, mask) => {
            let r = format_ident!("{}", r);
            if *mask == 0xffff_ffff {
                quote!(regs.#r = ::rl_game::port::IntoReg::into_reg(#v);)
            } else {
                quote!(regs.#r = (regs.#r & !#mask) | (::rl_game::port::IntoReg::into_reg(#v) & #mask);)
            }
        }
        Out::Wide => quote! {
            let w: u64 = ::rl_game::port::IntoReg64::into_reg64(#v);
            regs.eax = w as u32;
            regs.edx = (w >> 32) as u32;
        },
        Out::Flags => quote! {
            regs.eflags = (regs.eflags & !::rl_game::port::STATUS_FLAGS)
                | (::rl_game::port::IntoReg::into_reg(#v) & ::rl_game::port::STATUS_FLAGS);
        },
        // Pushed below, in stack order.
        Out::St(_) => quote!(),
    };
    let value = |i: usize| {
        if outputs.len() == 1 {
            quote!(out)
        } else {
            let i = syn::Index::from(i);
            quote!(out.#i)
        }
    };
    let parts = outputs.iter().enumerate().map(|(i, o)| write(o, value(i)));
    let mut st_out: Vec<(u32, usize)> =
        outputs.iter().enumerate().filter_map(|(i, o)| if let Out::St(n) = o { Some((*n, i)) } else { None }).collect();
    st_out.sort_unstable_by(|a, b| b.cmp(a));
    let pushes = st_out.iter().map(|(_, i)| {
        let v = value(*i);
        quote!(fpu.push(::rl_game::port::IntoSt::into_st(#v));)
    });
    let fpu_push = if st_out.is_empty() {
        quote!()
    } else {
        quote! {
            let mut fpu = ctx.fpu();
            #(#pushes)*
            ctx.set_fpu(&fpu);
        }
    };
    let writes = quote!(#(#parts)* #fpu_push);

    let pop = match &args.pop {
        Some(p) => p.base10_parse::<u32>()?,
        None => 4 * stack_args,
    };
    let check = match &args.check {
        Some(e) => quote!(::core::option::Option::Some(#e)),
        None => quote!(::core::option::Option::None),
    };
    let clobbers = match &args.clobbers {
        Some(c) => {
            const OK: [&str; 8] = ["eax", "ebx", "ecx", "edx", "esi", "edi", "ebp", "eflags"];
            let v: Vec<String> = c.value().split([',', ' ']).filter(|r| !r.is_empty()).map(str::to_string).collect();
            if let Some(bad) = v.iter().find(|r| !OK.contains(&r.as_str())) {
                return Err(syn::Error::new(c.span(), format!("`{bad}` is not a register (eax..ebp, eflags)")));
            }
            let covers = |o: &Out, r: &str| match o {
                Out::Reg(f, _) => *f == r,
                Out::Wide => r == "eax" || r == "edx",
                Out::Flags => r == "eflags",
                Out::St(_) => false,
            };
            if let Some(r) = v.iter().find(|r| outputs.iter().any(|o| covers(o, r))) {
                return Err(syn::Error::new(c.span(), format!("`{r}` is both an output and a clobber")));
            }
            v
        }
        None => Vec::new(),
    };
    let wrap = format_ident!("__port_wrap_{}", ident);
    let entry = format_ident!("__PORT_{}", ident.to_string().to_uppercase());
    let name = ident.to_string();
    let out_binding = if outputs.is_empty() { quote!(let () =) } else { quote!(let out =) };
    let frame: u32 = match &args.frame {
        Some(f) => f.base10_parse()?,
        None => 0,
    };
    // The function as written becomes `__port_impl_<name>`. `<name>` itself is the direct
    // entry: it pushes the stack arguments and reserves the return address, as the original's
    // `call` does; `__port_entry_<name>` (where the hook's wrapper enters too, with both already
    // on the stack) reports the entry ESP to `RL_ESP_TRACE` and reserves the frame.
    let impl_ident = format_ident!("__port_impl_{}", ident);
    let entry_ident = format_ident!("__port_entry_{}", ident);
    let mut imp = func.clone();
    imp.sig.ident = impl_ident.clone();
    imp.vis = syn::Visibility::Inherited;
    imp.attrs.retain(|a| !a.path().is_ident("doc"));
    let lint_attrs: Vec<_> = func.attrs.iter().filter(|a| !a.path().is_ident("doc")).collect();
    let attrs = &func.attrs;
    let vis = &func.vis;
    let output = &func.sig.output;
    let ctx_ty = match func.sig.inputs.first() {
        Some(FnArg::Typed(pt)) => pt.ty.clone(),
        _ => unreachable!(),
    };
    let pnames: Vec<_> = (0..params.len()).map(|i| format_ident!("__p{}", i)).collect();
    let ptys: Vec<_> = params
        .iter()
        .map(|p| match p {
            FnArg::Typed(pt) => pt.ty.clone(),
            _ => unreachable!(),
        })
        .collect();
    let slots = stack_args.max(pop / 4);
    let pushes = stack_slots.iter().map(|(n, i)| {
        let v = &pnames[*i];
        let off = 4 + 4 * n;
        quote!(::rl_game::port::Mem::wr32(ctx, base.wrapping_add(#off), ::rl_game::port::IntoReg::into_reg(#v));)
    });
    // A port that reads stack slots it has no parameter for (`pop` above its `stackN` inputs)
    // finds them where its Rust callers wrote them, at its own entry ESP: its direct entry
    // reserves nothing.
    let reserve = if slots > stack_args { 0 } else { 4 + 4 * slots };
    let resumable = args.resumable;
    let (call_ctx, enter) = if resumable {
        (quote!(&mut resumable), quote!(let mut resumable = ::rl_game::port::Resumable::enter(ctx);))
    } else {
        (quote!(ctx), quote!())
    };
    Ok(quote! {
        #imp

        #(#attrs)*
        #vis fn #ident(ctx: #ctx_ty, #(#pnames: #ptys),*) #output {
            ctx.push_call(#reserve, |ctx, base| {
                let _ = base;
                #(#pushes)*
                #entry_ident(ctx, #(#pnames),*)
            })
        }

        /// The port entered as by a jump (a tail `jmp` of the original): no return address
        /// or stack arguments pushed, the caller's are the callee's.
        #[doc(hidden)]
        #(#lint_attrs)*
        #vis fn #entry_ident(ctx: #ctx_ty, #(#pnames: #ptys),*) #output {
            let __esp_trace = ::rl_game::port::esp_trace::enter(#addr, ctx.sp());
            ctx.frame(#frame, |ctx| #impl_ident(ctx, #(#pnames),*))
        }

        #[doc(hidden)]
        #[allow(non_snake_case, clippy::unnecessary_cast)]
        fn #wrap(ctx: &mut ::rl_game::port::Ctx<'_>, regs: &mut ::rl_game::port::Regs) {
            #fpu_load
            #(#reads)*
            #fpu_pop
            #enter
            #out_binding #entry_ident(#call_ctx, #(#names),*);
            #writes
        }

        #[doc(hidden)]
        #[::rl_game::port::linkme::distributed_slice(::rl_game::port::PORTS)]
        #[linkme(crate = ::rl_game::port::linkme)]
        static #entry: ::rl_game::port::Port = ::rl_game::port::Port {
            addr: #addr,
            name: ::core::concat!(::core::module_path!(), "::", #name),
            abi: #abi,
            pop: #pop,
            check: #check,
            clobbers: &[#(#clobbers),*],
            resumable: #resumable,
            call: #wrap,
        };
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locs(s: &str) -> (Vec<String>, Vec<String>) {
        let (i, o) = parse_abi(s).unwrap();
        let i = i
            .iter()
            .map(|x| {
                let l = match x.loc {
                    In::Reg(r) => r.to_string(),
                    In::Stack(n) => format!("stack{n}"),
                    In::St(n) => format!("st{n}"),
                };
                format!("{l}={}:{}", x.name.clone().unwrap_or_default(), x.ty.clone().unwrap_or_default())
            })
            .collect();
        let o = o
            .iter()
            .map(|x| match x {
                Out::Reg(r, m) => format!("{r}/{m:x}"),
                Out::Wide => "wide".into(),
                Out::Flags => "flags".into(),
                Out::St(n) => format!("st{n}"),
            })
            .collect();
        (i, o)
    }

    #[test]
    fn register_and_stack_forms_parse_as_before() {
        assert_eq!(
            locs("eax=kind:u8, edx=amount:u16, stack1 -> al, edx:eax, flags"),
            (
                vec!["eax=kind:u8".into(), "edx=amount:u16".into(), "stack1=:".into()],
                vec!["eax/ff".into(), "wide".into(), "flags".into()]
            )
        );
        assert_eq!(locs("-> eax"), (vec![], vec!["eax/ffffffff".into()]));
        assert_eq!(locs("ebx"), (vec!["ebx=:".into()], vec![]));
        assert_eq!(locs(""), (vec![], vec![]));
    }

    #[test]
    fn x87_stack_values() {
        assert_eq!(
            locs("eax=ax:u32, st1=x:F80, st0=y:f64 -> st0, eax"),
            (
                vec!["eax=ax:u32".into(), "st1=x:F80".into(), "st0=y:f64".into()],
                vec!["st0".into(), "eax/ffffffff".into()]
            )
        );
        assert_eq!(locs("st0 -> st1, st0").1, ["st1", "st0"]);
        for bad in ["st1 -> st0", "st0, st0", "-> st2", "st0 -> st0, st0"] {
            assert!(parse_abi(bad).err().unwrap().contains("must be st0, st1"), "{bad}");
        }
        let err = |s: &str| parse_abi(s).err().unwrap();
        assert_eq!(err("st8"), "unknown input location `st8`");
        assert_eq!(err("-> st01"), "unknown output `st01`");
        assert_eq!(err("stack0x"), "unknown input location `stack0x`");
    }
}
