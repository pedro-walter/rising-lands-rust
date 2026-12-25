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
        keyword(input, "stride")?;
        let stride = input.parse()?;
        let mut count = None;
        if input.parse::<Option<Token![,]>>()?.is_some() {
            keyword(input, "count")?;
            count = Some(input.parse()?);
        }
        let body;
        braced!(body in input);
        let fields = body.parse_terminated(Field::parse, Token![,])?;
        Ok(View { attrs, vis, name, owned, base, stride, count, fields })
    }
}

pub fn expand(v: View) -> TokenStream {
    if let Some(owned) = v.owned.clone() {
        return expand_owned(v, owned).unwrap_or_else(|e| e.to_compile_error());
    }
    let View { attrs, vis, name, base, stride, count, fields, .. } = v;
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
                    pub const fn #addr(self, i: u32) -> u32 {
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
                    pub const fn #addr(self) -> u32 {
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
            pub addr: u32,
        }

        impl #name {
            /// Bytes from one record to the next.
            pub const STRIDE: u32 = #stride;
            /// The fields by name, in the order written (they may overlap and leave gaps).
            pub const FIELDS: &'static [::rl_mem::RecordField] = &[#(#names),*];
            #at
            #count
            /// The record at guest address `addr`.
            pub const fn from_addr(addr: u32) -> #name {
                #name { addr }
            }
            /// The record `n` strides away from this one (negative goes back).
            pub const fn offset(self, n: i32) -> #name {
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

/// `view!` with `owned`: the struct `owned` with a field for each byte of the record, and `name`, a handle
/// with the accessors of an ordinary view. With a base, an index past `count` is a place in guest memory, as in
/// the original.
fn expand_owned(v: View, owned: Ident) -> syn::Result<TokenStream> {
    let View { attrs, vis, name, base, stride: stride_lit, count, fields, .. } = v;
    let place = match (base, count) {
        (Some(b), Some(c)) => Some((b, c)),
        (None, None) => None,
        (Some(b), None) => return Err(syn::Error::new(b.span(), "an owned table with a base needs its `count`")),
        (None, Some(c)) => return Err(syn::Error::new(c.span(), "an owned table without a base knows its own length")),
    };
    let stride = number(&stride_lit)?;
    // The struct's fields, how each is read from the bytes `b` and written to them.
    let (mut decl, mut read, mut write) = (Vec::new(), Vec::new(), Vec::new());
    let (mut names, mut items) = (Vec::new(), Vec::new());
    let mut end = 0;
    let mut gap = |from: u32, to: u32| {
        let (f, n) = (format_ident!("gap_{:x}", from), (to - from) as usize);
        let (lo, hi) = (from as usize, to as usize);
        decl.push(quote!(#f: [u8; #n]));
        read.push(quote!(#f: b[#lo..#hi].try_into().expect("its size")));
        write.push(quote!(b[#lo..#hi].copy_from_slice(&self.#f);));
    };
    let mut gaps = Vec::new();
    for f in &fields {
        let off = number(&f.off)?;
        let size = match &f.ty {
            Type::Array(a) => scalar_size(&a.elem)? * number(&a.len)?,
            ty => scalar_size(ty)?,
        };
        if off < end || off + size > stride {
            return Err(syn::Error::new(f.off.span(), "fields of an owned record go up and do not overlap"));
        }
        if off > end {
            gaps.push((end, off));
        }
        end = off + size;
    }
    if end < stride {
        gaps.push((end, stride));
    }
    gaps.into_iter().for_each(|(from, to)| gap(from, to));
    for Field { attrs, name: f, ty, off } in &fields {
        let (set, text, at) = (format_ident!("set_{}", f), f.to_string(), number(off)? as usize);
        let d = format!("`{}` at `+{}`.", quote!(#ty), quote!(#off));
        decl.push(quote!(#(#attrs)* #[doc = ""] #[doc = #d] pub #f: #ty));
        // What the accessors work on, and what they do for a record past the end.
        let (table, past, set_past) = if place.is_some() {
            let at = match ty {
                Type::Array(a) => {
                    let elem = &a.elem;
                    quote!(self.place(#off).wrapping_add(i.wrapping_mul(<#elem as ::rl_mem::Scalar>::SIZE)))
                }
                _ => quote!(self.place(#off)),
            };
            (
                quote!(::rl_mem::Table<#owned> + ::rl_mem::Mem + ?Sized),
                quote!(if self.index >= Self::COUNT { return ::rl_mem::Scalar::read(t, #at); }),
                quote!(if self.index >= Self::COUNT { return ::rl_mem::Scalar::write(v, t, #at); }),
            )
        } else {
            (quote!(::rl_mem::Table<#owned> + ?Sized), quote!(), quote!())
        };
        if let Type::Array(a) = ty {
            let (elem, size) = (&a.elem, scalar_size(&a.elem)? as usize);
            let len = number(&a.len)? as usize;
            names.push(quote!(::rl_mem::RecordField { name: #text, off: #off, size: (#size * #len) as u32 }));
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
            items.push(quote! {
                #(#attrs)*
                pub fn #f<T: #table>(self, t: &T, i: u32) -> #elem {
                    #past
                    t.record(self.index).#f[i as usize]
                }
                #[doc = #d]
                pub fn #set<T: #table>(self, t: &mut T, i: u32, v: #elem) {
                    #set_past
                    t.record_mut(self.index).#f[i as usize] = v;
                }
            });
        } else {
            let to = at + scalar_size(ty)? as usize;
            names.push(quote!(::rl_mem::RecordField { name: #text, off: #off, size: (#to - #at) as u32 }));
            read.push(quote!(#f: <#ty>::from_le_bytes(b[#at..#to].try_into().expect("its size"))));
            write.push(quote!(b[#at..#to].copy_from_slice(&self.#f.to_le_bytes());));
            items.push(quote! {
                #(#attrs)*
                pub fn #f<T: #table>(self, t: &T) -> #ty {
                    #past
                    t.record(self.index).#f
                }
                #[doc = #d]
                pub fn #set<T: #table>(self, t: &mut T, v: #ty) {
                    #set_past
                    t.record_mut(self.index).#f = v;
                }
            });
        }
    }
    let n = stride as usize;
    let (place, at_doc) = match place {
        Some((base, count)) => (
            quote! {
                /// Where the original keeps record 0.
                pub const BASE: u32 = #base;
                /// Records in the table.
                pub const COUNT: u32 = #count;
                /// The address of the field at `off` of a record past the end of the table.
                const fn place(self, off: u32) -> u32 {
                    Self::BASE.wrapping_add(self.index.wrapping_mul(Self::STRIDE)).wrapping_add(off)
                }
            },
            "Record `index` of the table. One past its end is whatever the original has there in memory.",
        ),
        None => (quote!(), "Record `index` of the table. Using one that the table does not have panics."),
    };
    let doc = format!("The values of a [`{name}`]. The `gap_` fields are the bytes that no field names.");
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
            /// The fields by name, in the order of their places.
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
