//! `view!`: record views over guest memory (re-exported and documented as `rl_mem::view!`).

use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Ident, Token, Type, Visibility, braced};

pub struct View {
    attrs: Vec<Attribute>,
    vis: Visibility,
    name: Ident,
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
        Ok(View { attrs, vis, name, base, stride, count, fields })
    }
}

pub fn expand(v: View) -> proc_macro2::TokenStream {
    let View { attrs, vis, name, base, stride, count, fields } = v;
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
