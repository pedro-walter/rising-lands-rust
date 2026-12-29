//! `view!`: record views over guest memory, and records that a struct owns (re-exported and documented as
//! `rl_mem::view!`).

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Attribute, Expr, Ident, Token, Type, Visibility, braced};

pub struct View {
    attrs: Vec<Attribute>,
    vis: Visibility,
    name: Ident,
    /// The name of the struct that has the values, if the records are not in guest memory.
    owned: Option<Ident>,
    /// Whether the addresses stay in the module of the view.
    sealed: bool,
    base: Option<Expr>,
    stride: Expr,
    count: Option<Expr>,
    fields: Punctuated<Field, Token![,]>,
}

struct Field {
    attrs: Vec<Attribute>,
    name: Ident,
    ty: Type,
    off: Expr,
}

fn keyword(input: ParseStream<'_>, want: &str) -> syn::Result<()> {
    let k: Ident = input.parse()?;
    if k != want {
        return Err(syn::Error::new(k.span(), format!("expected `{want}`")));
    }
    Ok(())
}

impl Parse for Field {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let name = input.parse()?;
        input.parse::<Token![:]>()?;
        let ty = input.parse()?;
        input.parse::<Token![@]>()?;
        let off = input.parse()?;
        Ok(Field { attrs, name, ty, off })
    }
}

impl Parse for View {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis = input.parse()?;
        let name = input.parse()?;
        let base = if input.parse::<Option<Token![@]>>()?.is_some() { Some(input.parse()?) } else { None };
        input.parse::<Token![,]>()?;
        let mut owned = None;
        if input.fork().parse::<Ident>().is_ok_and(|k| k == "owned") {
            keyword(input, "owned")?;
            owned = Some(input.parse()?);
            input.parse::<Token![,]>()?;
        }
        let sealed = input.fork().parse::<Ident>().is_ok_and(|k| k == "sealed");
        if sealed {
            let k: Ident = input.parse()?;
            if owned.is_some() {
                return Err(syn::Error::new(k.span(), "an owned record has no address to seal"));
            }
            input.parse::<Token![,]>()?;
        }
        keyword(input, "stride")?;
        let stride = input.parse()?;
        let mut count = None;
        if input.parse::<Option<Token![,]>>()?.is_some() {
            keyword(input, "count")?;
            // A name before the braces is no struct literal.
            count = Some(input.call(Expr::parse_without_eager_brace)?);
        }
        let body;
        braced!(body in input);
        let fields = body.parse_terminated(Field::parse, Token![,])?;
        Ok(View { attrs, vis, name, owned, sealed, base, stride, count, fields })
    }
}

pub fn expand(v: View) -> TokenStream {
    if let Some(owned) = v.owned.clone() {
        return expand_owned(v, owned).unwrap_or_else(|e| e.to_compile_error());
    }
    let View { attrs, vis, name, sealed, base, stride, count, fields, .. } = v;
    let open = if sealed { quote!(#[allow(dead_code)]) } else { quote!(pub) };
    let addr_vis = if sealed { quote!() } else { quote!(pub) };
    let at = base.map(|b| {
        quote! {
            /// Guest address of record 0.
            pub const BASE: u32 = #b;
            /// Record `i` of the table at [`Self::BASE`] (not range checked).
            pub const fn at(i: u32) -> #name {
                #name { addr: Self::BASE.wrapping_add(i.wrapping_mul(Self::STRIDE)) }
            }
        }
    });
    let count = count.map(|c| {
        quote!(/// Records in the table.
        pub const COUNT: u32 = #c;)
    });
    let mut items = Vec::new();
    let mut names = Vec::new();
    for f in fields {
        let Field { attrs, name: f, ty, off } = f;
        let set = format_ident!("set_{}", f);
        let addr = format_ident!("{}_addr", f);
        let text = f.to_string();
        let size = match &ty {
            Type::Array(arr) => {
                let (elem, len) = (&arr.elem, &arr.len);
                quote!(<#elem as ::rl_mem::Scalar>::SIZE * #len)
            }
            ty => quote!(<#ty as ::rl_mem::Scalar>::SIZE),
        };
        names.push(quote!(::rl_mem::RecordField { name: #text, off: #off, size: #size }));
        let at_doc = |what: String| format!("{what} at `+{}`.", quote!(#off));
        match ty {
            Type::Array(arr) => {
                let elem = &arr.elem;
                let len = &arr.len;
                let len_c = format_ident!("{}_LEN", f.to_string().to_uppercase());
                let d = at_doc(format!("Element `i` of `[{}; {}]`", quote!(#elem), quote!(#len)));
                items.push(quote! {
                    /// Elements in the array field of the same name.
                    pub const #len_c: u32 = #len;
                    #(#attrs)*
                    #[doc = ""]
                    #[doc = #d]
                    pub fn #f<M: ::rl_mem::Mem + ?Sized>(self, m: &M, i: u32) -> #elem {
                        <#elem as ::rl_mem::Scalar>::read(m, self.#addr(i))
                    }
                    #[doc = #d]
                    pub fn #set<M: ::rl_mem::Mem + ?Sized>(self, m: &mut M, i: u32, v: #elem) {
                        ::rl_mem::Scalar::write(v, m, self.#addr(i))
                    }
                    /// Guest address of element `i` (not range checked).
                    #open const fn #addr(self, i: u32) -> u32 {
                        self.addr
                            .wrapping_add(#off)
                            .wrapping_add(i.wrapping_mul(<#elem as ::rl_mem::Scalar>::SIZE))
                    }
                });
            }
            ty => {
                let d = at_doc(format!("`{}`", quote!(#ty)));
                items.push(quote! {
                    #(#attrs)*
                    #[doc = ""]
                    #[doc = #d]
                    pub fn #f<M: ::rl_mem::Mem + ?Sized>(self, m: &M) -> #ty {
                        <#ty as ::rl_mem::Scalar>::read(m, self.#addr())
                    }
                    #[doc = #d]
                    pub fn #set<M: ::rl_mem::Mem + ?Sized>(self, m: &mut M, v: #ty) {
                        ::rl_mem::Scalar::write(v, m, self.#addr())
                    }
                    /// Guest address of the field.
                    #open const fn #addr(self) -> u32 {
                        self.addr.wrapping_add(#off)
                    }
                });
            }
        }
    }
    quote! {
        #(#attrs)*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #vis struct #name {
            /// Guest address of the record.
            #addr_vis addr: u32,
        }

        impl #name {
            /// Bytes from one record to the next.
            pub const STRIDE: u32 = #stride;
            /// The fields by name, in the order written (they may overlap and leave gaps).
            pub const FIELDS: &'static [::rl_mem::RecordField] = &[#(#names),*];
            #at
            #count
            /// The record at guest address `addr`.
            #open const fn from_addr(addr: u32) -> #name {
                #name { addr }
            }
            /// The record `n` strides away from this one (negative goes back).
            #open const fn offset(self, n: i32) -> #name {
                #name { addr: self.addr.wrapping_add((n as u32).wrapping_mul(Self::STRIDE)) }
            }
            #(#items)*
        }
    }
}

/// A literal number: an offset or a length.
fn number(e: &Expr) -> syn::Result<u32> {
    match e {
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(n), .. }) => n.base10_parse(),
        e => Err(syn::Error::new(e.span(), "an owned record needs a literal number here")),
    }
}

/// The size of a scalar type.
fn scalar_size(ty: &Type) -> syn::Result<u32> {
    match quote!(#ty).to_string().as_str() {
        "u8" | "i8" => Ok(1),
        "u16" | "i16" => Ok(2),
        "u32" | "i32" => Ok(4),
        _ => Err(syn::Error::new(ty.span(), "an owned record has fields of u8 to u32, i8 to i32 and arrays of them")),
    }
}

/// Where the original keeps an owned table: `@ base` or `@ *pointer`.
struct Place {
    base: TokenStream,
    count: Expr,
    pointer: bool,
}

/// The fields that get a place of their own in an owned record, by index in the order written: the longest
/// first, of equal ones the first written. The others are bytes of these.
fn stored(spans: &[(u32, u32)]) -> Vec<bool> {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(spans[i].1 - spans[i].0));
    let mut stored = vec![false; spans.len()];
    for i in order {
        let (lo, hi) = spans[i];
        stored[i] = !spans.iter().zip(&stored).any(|(s, stored)| *stored && s.0 < hi && lo < s.1);
    }
    stored
}

/// `view!` with `owned`: the struct `owned` that has every byte of the record once, and `name`, a handle with
/// the accessors of an ordinary view. With a place, an index past `count` is that place's memory, as in the
/// original.
fn expand_owned(v: View, owned: Ident) -> syn::Result<TokenStream> {
    let View { attrs, vis, name, base, stride: stride_lit, count, fields, .. } = v;
    let place = match (base, count) {
        (Some(Expr::Unary(syn::ExprUnary { op: syn::UnOp::Deref(_), expr, .. })), Some(count)) => {
            Some(Place { base: quote!(#expr), count, pointer: true })
        }
        (Some(b), Some(count)) => Some(Place { base: quote!(#b), count, pointer: false }),
        (None, None) => None,
        (Some(b), None) => return Err(syn::Error::new(b.span(), "an owned table with a base needs its `count`")),
        (None, Some(c)) => return Err(syn::Error::new(c.span(), "an owned table without a base knows its own length")),
    };
    let stride = number(&stride_lit)?;
    let mut spans = Vec::new();
    for f in &fields {
        let off = number(&f.off)?;
        let size = match &f.ty {
            Type::Array(a) => scalar_size(&a.elem)? * number(&a.len)?,
            ty => scalar_size(ty)?,
        };
        if off + size > stride {
            return Err(syn::Error::new(f.off.span(), "the field runs past the end of the record"));
        }
        spans.push((off, off + size));
    }
    let stored = stored(&spans);
    // The struct's fields, how each is read from the bytes `b` and written to them, and its byte `at`.
    let (mut decl, mut read, mut write) = (Vec::new(), Vec::new(), Vec::new());
    let (mut byte, mut set_byte) = (Vec::new(), Vec::new());
    let mut own: Vec<_> = spans.iter().zip(&stored).filter(|(_, stored)| **stored).map(|(s, _)| *s).collect();
    own.sort_unstable();
    own.push((stride, stride));
    let mut end = 0;
    for (lo, hi) in own {
        if lo > end {
            let (f, n) = (format_ident!("gap_{:x}", end), (lo - end) as usize);
            let (from, to) = (end as usize, lo as usize);
            decl.push(quote!(#f: [u8; #n]));
            read.push(quote!(#f: b[#from..#to].try_into().expect("its size")));
            write.push(quote!(b[#from..#to].copy_from_slice(&self.#f);));
            byte.push(quote!(#from..#to => self.#f[at - #from],));
            set_byte.push(quote!(#from..#to => self.#f[at - #from] = v,));
        }
        end = hi;
    }
    let (mut names, mut items) = (Vec::new(), Vec::new());
    for ((Field { attrs, name: f, ty, off }, &(lo, hi)), stored) in fields.iter().zip(&spans).zip(stored) {
        let (set, text) = (format_ident!("set_{}", f), f.to_string());
        let (at, to) = (lo as usize, hi as usize);
        let d = format!("`{}` at `+{}`.", quote!(#ty), quote!(#off));
        // One value: the field, or an element of it.
        let (elem, len) = match ty {
            Type::Array(a) => (&*a.elem, Some(number(&a.len)? as usize)),
            ty => (ty, None),
        };
        let size = scalar_size(elem)? as usize;
        let (arg, step) = match len {
            Some(_) => (quote!(, i: u32), quote!(.wrapping_add(i.wrapping_mul(#size as u32)))),
            None => (quote!(), quote!()),
        };
        let (table, past, set_past) = if place.is_some() {
            (
                quote!(::rl_mem::Table<#owned> + ::rl_mem::Beyond + ?Sized),
                quote! {
                    if self.index >= Self::COUNT {
                        let mut b = [0; #size];
                        t.rd_beyond(self.place(t, #off)#step, &mut b);
                        return <#elem>::from_le_bytes(b);
                    }
                },
                quote! {
                    if self.index >= Self::COUNT {
                        let at = self.place(t, #off)#step;
                        return t.wr_beyond(at, &v.to_le_bytes());
                    }
                },
            )
        } else {
            (quote!(::rl_mem::Table<#owned> + ?Sized), quote!(), quote!())
        };
        names.push(quote!(::rl_mem::RecordField { name: #text, off: #off, size: (#to - #at) as u32 }));
        let (get, put) = if stored {
            decl.push(quote!(#(#attrs)* #[doc = ""] #[doc = #d] pub #f: #ty));
            if len.is_some() {
                // The element with the byte `at`, and which byte of it.
                let (e, k) = match size {
                    1 => (quote!(at - #at), quote!(0)),
                    _ => (quote!((at - #at) / #size), quote!((at - #at) % #size)),
                };
                read.push(quote! {
                    #f: ::core::array::from_fn(|i| {
                        let at = #at + i * #size;
                        <#elem>::from_le_bytes(b[at..at + #size].try_into().expect("its size"))
                    })
                });
                write.push(quote! {
                    for (i, v) in self.#f.iter().enumerate() {
                        let at = #at + i * #size;
                        b[at..at + #size].copy_from_slice(&v.to_le_bytes());
                    }
                });
                byte.push(quote!(#at..#to => self.#f[#e].to_le_bytes()[#k],));
                set_byte.push(quote! {
                    #at..#to => {
                        let e = &mut self.#f[#e];
                        let mut b = e.to_le_bytes();
                        b[#k] = v;
                        *e = <#elem>::from_le_bytes(b);
                    }
                });
                if place.is_some() {
                    (
                        quote! {
                            match t.record(self.index).#f.get(i as usize) {
                                Some(v) => *v,
                                None => <#elem>::from_le_bytes(self.past_field(t, (#off as u32)#step)),
                            }
                        },
                        quote! {
                            match t.record_mut(self.index).#f.get_mut(i as usize) {
                                Some(e) => *e = v,
                                None => self.set_past_field(t, (#off as u32)#step, v.to_le_bytes()),
                            }
                        },
                    )
                } else {
                    (quote!(t.record(self.index).#f[i as usize]), quote!(t.record_mut(self.index).#f[i as usize] = v;))
                }
            } else {
                read.push(quote!(#f: <#ty>::from_le_bytes(b[#at..#to].try_into().expect("its size"))));
                write.push(quote!(b[#at..#to].copy_from_slice(&self.#f.to_le_bytes());));
                byte.push(quote!(#at..#to => self.#f.to_le_bytes()[at - #at],));
                set_byte.push(quote! {
                    #at..#to => {
                        let mut b = self.#f.to_le_bytes();
                        b[at - #at] = v;
                        self.#f = <#ty>::from_le_bytes(b);
                    }
                });
                (quote!(t.record(self.index).#f), quote!(t.record_mut(self.index).#f = v;))
            }
        } else {
            // Bytes of other fields.
            let (first, past, set_past) = match len {
                Some(n) if place.is_some() => (
                    quote!(#at + i as usize * #size),
                    quote! {
                        if i as usize >= #n {
                            return <#elem>::from_le_bytes(self.past_field(t, (#off as u32)#step));
                        }
                    },
                    quote! {
                        if i as usize >= #n {
                            return self.set_past_field(t, (#off as u32)#step, v.to_le_bytes());
                        }
                    },
                ),
                Some(n) => (
                    quote!({
                        assert!((i as usize) < #n, "element {i} of {}", #text);
                        #at + i as usize * #size
                    }),
                    quote!(),
                    quote!(),
                ),
                None => (quote!(#at), quote!(), quote!()),
            };
            (
                quote! {
                    #past
                    let (r, first) = (t.record(self.index), #first);
                    <#elem>::from_le_bytes(::core::array::from_fn(|k| r.byte(first + k)))
                },
                quote! {
                    #set_past
                    let (r, first) = (t.record_mut(self.index), #first);
                    v.to_le_bytes().into_iter().enumerate().for_each(|(k, b)| r.set_byte(first + k, b));
                },
            )
        };
        items.push(quote! {
            #(#attrs)*
            #[doc = ""]
            #[doc = #d]
            pub fn #f<T: #table>(self, t: &T #arg) -> #elem {
                #past
                #get
            }
            #[doc = #d]
            pub fn #set<T: #table>(self, t: &mut T #arg, v: #elem) {
                #set_past
                #put
            }
        });
    }
    let n = stride as usize;
    let (place, at_doc) = match place {
        Some(Place { base, count, pointer }) => {
            let (base, start) = if pointer {
                (
                    quote!(/// Where the original keeps the address of record 0.
                    pub const POINTER: u32 = #base;),
                    quote!(<u32 as ::rl_mem::Scalar>::read(m, Self::POINTER)),
                )
            } else {
                (
                    quote!(/// Where the original keeps record 0.
                    pub const BASE: u32 = #base;),
                    quote!(Self::BASE),
                )
            };
            (
                quote! {
                    #base
                    /// Records in the table.
                    pub const COUNT: u32 = #count;
                    /// The address of the field at `off` of a record past the end of the table.
                    fn place<M: ::rl_mem::Mem + ?Sized>(self, m: &M, off: u32) -> u32 {
                        let _ = m;
                        #start.wrapping_add(self.index.wrapping_mul(Self::STRIDE)).wrapping_add(off)
                    }
                    /// The bytes at `off` from the start of a record of the table, for an index past the end of an array in
                    /// it: other fields, or what the original has behind the record.
                    #[allow(dead_code)]
                    #[cold]
                    fn past_field<const N: usize, T>(self, t: &T, off: u32) -> [u8; N]
                    where
                        T: ::rl_mem::Table<#owned> + ::rl_mem::Beyond + ?Sized,
                    {
                        if off <= Self::STRIDE - N as u32 {
                            let r = t.record(self.index);
                            return ::core::array::from_fn(|k| r.byte(off as usize + k));
                        }
                        let mut b = [0; N];
                        t.rd_beyond(self.place(t, off), &mut b);
                        b
                    }
                    /// Sets the bytes that [`Self::past_field`] gives.
                    #[allow(dead_code)]
                    #[cold]
                    fn set_past_field<const N: usize, T>(self, t: &mut T, off: u32, v: [u8; N])
                    where
                        T: ::rl_mem::Table<#owned> + ::rl_mem::Beyond + ?Sized,
                    {
                        if off <= Self::STRIDE - N as u32 {
                            let r = t.record_mut(self.index);
                            return v.into_iter().enumerate().for_each(|(k, b)| r.set_byte(off as usize + k, b));
                        }
                        let at = self.place(t, off);
                        t.wr_beyond(at, &v);
                    }
                },
                "Record `index` of the table. One past its end is whatever the original has there in memory.",
            )
        }
        None => (quote!(), "Record `index` of the table. Using one that the table does not have panics."),
    };
    let doc = format!(
        "The values of a [`{name}`], each byte once: a field that overlaps a longer one is no field here. The \
         `gap_` fields are the bytes that no field names."
    );
    Ok(quote! {
        #[doc = #doc]
        #[derive(Clone, Debug, PartialEq, Eq)]
        #vis struct #owned {
            #(#decl,)*
        }

        impl #owned {
            /// Takes a record from the original's bytes.
            pub fn from_bytes(b: &[u8; #n]) -> Self {
                Self { #(#read,)* }
            }

            /// The record as the original keeps it, each byte.
            pub fn to_bytes(&self) -> [u8; #n] {
                let mut b = [0; #n];
                #(#write)*
                b
            }

            /// Byte `at` of the record as the original keeps it.
            #[inline]
            pub fn byte(&self, at: usize) -> u8 {
                match at {
                    #(#byte)*
                    _ => panic!("byte {at:#x} of a record"),
                }
            }

            /// Sets the byte that [`Self::byte`] gives.
            #[inline]
            pub fn set_byte(&mut self, at: usize, v: u8) {
                match at {
                    #(#set_byte)*
                    _ => panic!("byte {at:#x} of a record"),
                }
            }
        }

        #(#attrs)*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #vis struct #name {
            /// Which record of the table it is.
            pub index: u32,
        }

        impl #name {
            /// Bytes from one record to the next where the original keeps them.
            pub const STRIDE: u32 = #stride_lit;
            /// The fields by name, in the order written (they may overlap and leave gaps).
            pub const FIELDS: &'static [::rl_mem::RecordField] = &[#(#names),*];
            #place
            #[doc = #at_doc]
            pub const fn at(index: u32) -> #name {
                #name { index }
            }
            #(#items)*
        }
    })
}
