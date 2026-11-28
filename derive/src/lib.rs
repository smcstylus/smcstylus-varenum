// smcstylus-varenum – the Pack and TreeNode derive macros.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Derive macros of `smcstylus-varenum`: `#[derive(Pack)]` and `#[derive(TreeNode)]`.
//!
//! Use them through the main crate (`smcstylus_varenum::{Pack, TreeNode}`); the documentation lives there.
//! The generated code contains no `unsafe`, no `#[allow]`, no panicking call and no slice indexing, uses
//! fully qualified paths only, and marks every impl `#[automatically_derived]`.

#![forbid(unsafe_code)]

use proc_macro::TokenStream;
use proc_macro2::{Ident, Span, TokenStream as Tokens, TokenTree};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Attribute, Data, DeriveInput, Error, Fields, GenericArgument, PathArguments, Result, Type};

/// Stores a struct or enum as packed bytes.
///
/// Generates `<Name>Ref<'a>`, a `Copy` view with the same shape, and `impl Pack for Name`.
/// Attributes: `#[varenum(copy)]`, `#[varenum(view = Ident)]`, `#[varenum(crate = path)]` on the type;
/// `#[varenum(compact)]` on an `f64` / `f32` field.
#[proc_macro_derive(Pack, attributes(varenum))]
pub fn derive_pack(input: TokenStream) -> TokenStream {
    expand(input, false)
}

/// Stores a recursive struct or enum as a packed tree.
///
/// Child fields are recognized by spelling: `Box<Self>`, `Option<Box<Self>>`, `Vec<Self>`,
/// `Vec<Vec<Self>>`. Generates `<Name>Ref<'a>` (view), `<Name>New<'a>` (builder input) and
/// `impl TreeNode for Name`. Attributes: `#[varenum(view = Ident)]`, `#[varenum(new = Ident)]`,
/// `#[varenum(crate = path)]` on the type; `#[varenum(compact)]` on an `f64` / `f32` field.
#[proc_macro_derive(TreeNode, attributes(varenum))]
pub fn derive_tree_node(input: TokenStream) -> TokenStream {
    expand(input, true)
}

fn expand(input: TokenStream, tree: bool) -> TokenStream {
    let input = syn::parse_macro_input!(input as DeriveInput);
    let out = Model::parse(&input, tree).and_then(|m| if tree { m.tree_node() } else { m.pack() });
    out.unwrap_or_else(Error::into_compile_error).into()
}

/// What a field is, for the encoding.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Any `Pack` type.
    Data,
    /// `f64` / `f32` with `#[varenum(compact)]`; the number is the byte width.
    Compact(usize),
    /// `Box<Self>`.
    Child,
    /// `Option<Box<Self>>`.
    OptChild,
    /// `Vec<Self>`.
    Kids,
    /// `Vec<Vec<Self>>`.
    Rows,
}

struct Field {
    /// Name in the original type (`None` for tuple fields).
    name: Option<Ident>,
    /// Local binding used in generated code.
    bind: Ident,
    /// The declared type, with `Self` replaced by the type's name.
    ty: Tokens,
    ty_span: Span,
    vis: Tokens,
    docs: Vec<Tokens>,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Named,
    Tuple,
    Unit,
}

struct Variant {
    /// `None` for a struct.
    name: Option<Ident>,
    shape: Shape,
    fields: Vec<Field>,
    docs: Vec<Tokens>,
}

struct Model {
    name: Ident,
    vis: Tokens,
    krate: Tokens,
    view: Ident,
    new: Ident,
    copy: bool,
    is_enum: bool,
    variants: Vec<Variant>,
}

/// Type-level `#[varenum(..)]` options.
#[derive(Default)]
struct Options {
    copy: Option<Span>,
    view: Option<Ident>,
    new: Option<Ident>,
    krate: Option<syn::Path>,
}

fn type_options(attrs: &[Attribute]) -> Result<Options> {
    let mut o = Options::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("varenum")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("copy") {
                o.copy = Some(meta.path.span());
            } else if meta.path.is_ident("view") {
                o.view = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("new") {
                o.new = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("crate") {
                o.krate = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("compact") {
                return Err(meta.error("`compact` goes on an `f64` or `f32` field, not on the type"));
            } else {
                return Err(meta.error("unknown varenum attribute; expected `copy`, `view = Ident`, `new = Ident` or `crate = path`"));
            }
            Ok(())
        })?;
    }
    Ok(o)
}

/// True when the field carries `#[varenum(compact)]`.
fn field_compact(attrs: &[Attribute]) -> Result<bool> {
    let mut compact = false;
    for attr in attrs.iter().filter(|a| a.path().is_ident("varenum")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("compact") {
                compact = true;
                Ok(())
            } else {
                Err(meta.error("unknown varenum field attribute; expected `compact`"))
            }
        })?;
    }
    Ok(compact)
}

fn docs(attrs: &[Attribute]) -> Vec<Tokens> {
    attrs.iter().filter(|a| a.path().is_ident("doc")).map(ToTokens::to_token_stream).collect()
}

/// `Wrapper<Inner>` -> `Inner`, matching the last path segment by name.
fn inner<'t>(ty: &'t Type, wrapper: &str) -> Option<&'t Type> {
    let Type::Path(p) = ty else { return None };
    if p.qself.is_some() {
        return None;
    }
    let last = p.path.segments.last()?;
    if last.ident != wrapper {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else { return None };
    let mut it = args.args.iter();
    match (it.next(), it.next()) {
        (Some(GenericArgument::Type(t)), None) => Some(t),
        _ => None,
    }
}

/// True for the type `Self` or the type's own name.
fn is_self(ty: &Type, name: &Ident) -> bool {
    match ty {
        Type::Path(p) if p.qself.is_none() => p.path.is_ident("Self") || p.path.is_ident(name),
        _ => false,
    }
}

/// True when `Self` or the type's own name appears anywhere in the tokens.
fn mentions(tokens: Tokens, name: &Ident) -> bool {
    tokens.into_iter().any(|t| match t {
        TokenTree::Ident(i) => i == "Self" || i == *name,
        TokenTree::Group(g) => mentions(g.stream(), name),
        _ => false,
    })
}

/// Replaces every `Self` by the type's name, so the type can be named outside its impl.
fn unself(tokens: Tokens, name: &Ident) -> Tokens {
    tokens
        .into_iter()
        .map(|t| match t {
            TokenTree::Ident(i) if i == "Self" => TokenTree::Ident(Ident::new(&name.to_string(), i.span())),
            TokenTree::Group(g) => {
                let mut ng = proc_macro2::Group::new(g.delimiter(), unself(g.stream(), name));
                ng.set_span(g.span());
                TokenTree::Group(ng)
            }
            other => other,
        })
        .collect()
}

/// The byte width of a compact float type, by spelling.
fn float_width(ty: &Type) -> Option<usize> {
    let Type::Path(p) = ty else { return None };
    let last = p.path.segments.last()?;
    if last.ident == "f64" {
        Some(8)
    } else if last.ident == "f32" {
        Some(4)
    } else {
        None
    }
}

impl Model {
    fn parse(input: &DeriveInput, tree: bool) -> Result<Model> {
        let derive = if tree { "TreeNode" } else { "Pack" };
        if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
            return Err(Error::new(
                input.generics.span(),
                format!("`derive({derive})` does not support generic or lifetime-carrying types"),
            ));
        }
        let o = type_options(&input.attrs)?;
        let name = input.ident.clone();
        if tree {
            if let Some(span) = o.copy {
                return Err(Error::new(span, "`#[varenum(copy)]` applies to `derive(Pack)` only: a tree node is never its own view"));
            }
        } else if let Some(new) = &o.new {
            return Err(Error::new(new.span(), "`#[varenum(new = ..)]` applies to `derive(TreeNode)` only"));
        }
        let krate = match &o.krate {
            Some(path) => path.to_token_stream(),
            None => quote!(::smcstylus_varenum),
        };
        let (is_enum, variants) = match &input.data {
            Data::Struct(s) => (false, vec![variant(None, &s.fields, &[], &name, tree)?]),
            Data::Enum(e) => {
                if e.variants.is_empty() {
                    return Err(Error::new(name.span(), format!("`derive({derive})` needs at least one variant")));
                }
                if e.variants.len() > 256 {
                    return Err(Error::new(name.span(), format!("`derive({derive})` supports at most 256 variants (one tag byte)")));
                }
                let vs = e
                    .variants
                    .iter()
                    .map(|v| variant(Some(v.ident.clone()), &v.fields, &v.attrs, &name, tree))
                    .collect::<Result<Vec<_>>>()?;
                (true, vs)
            }
            Data::Union(u) => {
                return Err(Error::new(u.union_token.span(), format!("`derive({derive})` does not support unions")));
            }
        };
        Ok(Model {
            view: o.view.unwrap_or_else(|| format_ident!("{}Ref", name)),
            new: o.new.unwrap_or_else(|| format_ident!("{}New", name)),
            copy: o.copy.is_some(),
            vis: input.vis.to_token_stream(),
            name,
            krate,
            is_enum,
            variants,
        })
    }
}

fn variant(name: Option<Ident>, fields: &Fields, attrs: &[Attribute], ty_name: &Ident, tree: bool) -> Result<Variant> {
    let shape = match fields {
        Fields::Named(_) => Shape::Named,
        Fields::Unnamed(_) => Shape::Tuple,
        Fields::Unit => Shape::Unit,
    };
    let mut out = Vec::new();
    for (i, f) in fields.iter().enumerate() {
        let compact = field_compact(&f.attrs)?;
        let boxed_self = inner(&f.ty, "Box").is_some_and(|t| is_self(t, ty_name));
        let opt_boxed_self =
            inner(&f.ty, "Option").and_then(|t| inner(t, "Box")).is_some_and(|t| is_self(t, ty_name));
        let vec_self = inner(&f.ty, "Vec").is_some_and(|t| is_self(t, ty_name));
        let rows_self = inner(&f.ty, "Vec").and_then(|t| inner(t, "Vec")).is_some_and(|t| is_self(t, ty_name));
        let kind = if compact {
            match float_width(&f.ty) {
                Some(w) => Kind::Compact(w),
                None => return Err(Error::new(f.ty.span(), "`#[varenum(compact)]` applies to `f64` and `f32` fields only")),
            }
        } else if tree {
            if boxed_self {
                Kind::Child
            } else if opt_boxed_self {
                Kind::OptChild
            } else if vec_self {
                Kind::Kids
            } else if rows_self {
                Kind::Rows
            } else if mentions(f.ty.to_token_stream(), ty_name) {
                return Err(Error::new(
                    f.ty.span(),
                    "unsupported child field shape; `derive(TreeNode)` recognizes `Box<Self>`, `Option<Box<Self>>`, `Vec<Self>` and `Vec<Vec<Self>>`",
                ));
            } else {
                Kind::Data
            }
        } else {
            if boxed_self || opt_boxed_self {
                return Err(Error::new(
                    f.ty.span(),
                    "a recursive `Box<Self>` field needs `#[derive(TreeNode)]`; `derive(Pack)` nests only through `Vec<Self>`",
                ));
            }
            Kind::Data
        };
        out.push(Field {
            name: f.ident.clone(),
            bind: format_ident!("__f{}", i),
            ty: unself(f.ty.to_token_stream(), ty_name),
            ty_span: f.ty.span(),
            vis: f.vis.to_token_stream(),
            docs: docs(&f.attrs),
            kind,
        });
    }
    Ok(Variant { name, shape, fields: out, docs: docs(attrs) })
}

impl Variant {
    /// `Type::Variant` or `Type`, for a pattern or a constructor of type `ty`.
    fn path(&self, ty: &Ident) -> Tokens {
        match &self.name {
            Some(v) => quote!(#ty::#v),
            None => quote!(#ty),
        }
    }

    /// A pattern over `ty` binding the fields for which `bind` is true (the others are ignored).
    fn pattern(&self, ty: &Ident, bind: impl Fn(&Field) -> bool) -> Tokens {
        let path = self.path(ty);
        match self.shape {
            Shape::Unit => path,
            Shape::Tuple => {
                let parts = self.fields.iter().map(|f| {
                    if bind(f) {
                        f.bind.to_token_stream()
                    } else {
                        quote!(_)
                    }
                });
                quote!(#path(#(#parts),*))
            }
            Shape::Named => {
                let parts = self.fields.iter().map(|f| {
                    let name = &f.name;
                    if bind(f) {
                        let b = &f.bind;
                        quote!(#name: #b)
                    } else {
                        quote!(#name: _)
                    }
                });
                quote!(#path { #(#parts),* })
            }
        }
    }

    /// A value of type `ty` built from one expression per field.
    fn construct(&self, ty: &Ident, value: impl Fn(&Field) -> Tokens) -> Tokens {
        let path = self.path(ty);
        match self.shape {
            Shape::Unit => path,
            Shape::Tuple => {
                let parts = self.fields.iter().map(&value);
                quote!(#path(#(#parts),*))
            }
            Shape::Named => {
                let parts = self.fields.iter().map(|f| {
                    let name = &f.name;
                    let v = value(f);
                    quote!(#name: #v)
                });
                quote!(#path { #(#parts),* })
            }
        }
    }

    /// The fields of a generated type (`ty_of` gives each field's type), in this variant's shape.
    fn declare(&self, in_enum: bool, ty_name: &Ident, ty_of: impl Fn(&Field) -> Tokens) -> Tokens {
        let fallback = format!("Same as in `{ty_name}`.");
        let parts = self.fields.iter().map(|f| {
            let ty = ty_of(f);
            let docs = &f.docs;
            let docs = if docs.is_empty() { quote!(#[doc = #fallback]) } else { quote!(#(#docs)*) };
            // Enum variant fields take no visibility; struct fields keep the original one.
            let vis = if in_enum { None } else { Some(&f.vis) };
            match &f.name {
                Some(name) => quote!(#docs #vis #name: #ty),
                None if in_enum => quote!(#ty),
                None => quote!(#vis #ty),
            }
        });
        match self.shape {
            Shape::Unit => Tokens::new(),
            Shape::Tuple => quote!((#(#parts),*)),
            Shape::Named => quote!({ #(#parts),* }),
        }
    }

    fn has(&self, kind: Kind) -> bool {
        self.fields.iter().any(|f| f.kind == kind)
    }

    fn is_childless(&self) -> bool {
        self.fields.iter().all(|f| matches!(f.kind, Kind::Data | Kind::Compact(_)))
    }
}

impl Model {
    /// The definition of a generated type shaped like the input.
    fn define(&self, name: &Ident, lifetime: bool, derives: Tokens, what: &str, ty_of: impl Fn(&Field) -> Tokens) -> Tokens {
        let vis = &self.vis;
        let lt = if lifetime { quote!(<'a>) } else { Tokens::new() };
        let doc = format!("{what} of [`{}`], generated by its derive.", self.name);
        let fallback = format!("Same as in `{}`.", self.name);
        if self.is_enum {
            let vs = self.variants.iter().map(|v| {
                let vname = &v.name;
                let fields = v.declare(true, &self.name, &ty_of);
                let docs = &v.docs;
                let docs = if docs.is_empty() { quote!(#[doc = #fallback]) } else { quote!(#(#docs)*) };
                quote!(#docs #vname #fields)
            });
            quote! {
                #[doc = #doc]
                #derives
                #vis enum #name #lt { #(#vs),* }
            }
        } else {
            let Some(v) = self.variants.first() else { return Tokens::new() };
            let fields = v.declare(false, &self.name, &ty_of);
            let semi = if v.shape == Shape::Named { Tokens::new() } else { quote!(;) };
            quote! {
                #[doc = #doc]
                #derives
                #vis struct #name #lt #fields #semi
            }
        }
    }

    /// One `match` over the variant tag read from `tag`, with variant 0 as the fallback for an unknown tag.
    /// For a struct: the single body.
    fn by_tag(&self, tag: Tokens, body: impl Fn(&Variant) -> Tokens) -> Tokens {
        if !self.is_enum {
            return self.variants.first().map(&body).unwrap_or_default();
        }
        let arms = self.variants.iter().enumerate().skip(1).map(|(i, v)| {
            let tag = i as u8;
            let b = body(v);
            quote!(#tag => { #b })
        });
        let first = self.variants.first().map(&body).unwrap_or_default();
        quote! {
            match #tag {
                #(#arms)*
                _ => { #first }
            }
        }
    }

    /// One `match` over a value of type `ty`; `body` gets each variant and its tag-writing statement.
    fn by_value(&self, value: Tokens, ty: &Ident, bind: impl Fn(&Field) -> bool + Copy, body: impl Fn(&Variant, Tokens) -> Tokens) -> Tokens {
        let arms = self.variants.iter().enumerate().map(|(i, v)| {
            let pat = v.pattern(ty, bind);
            let tag = i as u8;
            let put_tag = if self.is_enum { quote!(__w.u8(#tag);) } else { Tokens::new() };
            let b = body(v, put_tag);
            quote!(#pat => { #b })
        });
        quote!(match #value { #(#arms)* })
    }

    /// `SIZE` of the whole type from the sizes of its data fields.
    fn size(&self, tree_free: bool) -> Tokens {
        let k = &self.krate;
        let sizes = self.variants.iter().map(|v| {
            let parts = v.fields.iter().map(|f| {
                let ty = &f.ty;
                match f.kind {
                    Kind::Data if tree_free => quote!(<#ty as #k::Pack>::SIZE),
                    _ => quote!(::core::option::Option::None),
                }
            });
            quote!(#k::glue::size_sum(&[#(#parts),*]))
        });
        if self.is_enum {
            quote!(#k::glue::size_enum(&[#(#sizes),*]))
        } else {
            quote!(#(#sizes)*)
        }
    }

    /// Expression reading one data field from the reader expression `r`.
    fn read(&self, f: &Field, r: &Tokens) -> Tokens {
        let k = &self.krate;
        let ty = &f.ty;
        match f.kind {
            Kind::Compact(8) => quote!(#k::glue::compact_f64_view(#r)),
            Kind::Compact(_) => quote!(#k::glue::compact_f32_view(#r)),
            _ => quote_spanned!(f.ty_span=> <#ty as #k::Pack>::view(#r)),
        }
    }

    /// Statement writing one data field, given as a view expression, to `__w`.
    fn write(&self, f: &Field, view: Tokens) -> Tokens {
        let k = &self.krate;
        let ty = &f.ty;
        match f.kind {
            Kind::Compact(8) => quote!(#k::glue::compact_f64_pack(#view, __w);),
            Kind::Compact(_) => quote!(#k::glue::compact_f32_pack(#view, __w);),
            _ => quote_spanned!(f.ty_span=> <#ty as #k::Pack>::pack(#view, __w);),
        }
    }

    /// Statement skipping one data field in `__r`.
    fn skip(&self, f: &Field) -> Tokens {
        let k = &self.krate;
        let ty = &f.ty;
        match f.kind {
            Kind::Compact(w) => quote!(#k::glue::compact_skip(__r, #w);),
            Kind::Data => quote!(<#ty as #k::Pack>::skip(__r);),
            Kind::Child => Tokens::new(),
            Kind::OptChild => quote!(#k::glue::skip_byte(__r);),
            Kind::Kids => quote!(#k::glue::skip_count(__r);),
            Kind::Rows => quote!(#k::glue::skip_rows(__r);),
        }
    }

    /// The view expression of an owned data field bound by reference to `f.bind`.
    fn as_view(&self, f: &Field) -> Tokens {
        let k = &self.krate;
        let ty = &f.ty;
        let b = &f.bind;
        match f.kind {
            Kind::Compact(_) => quote!(*#b),
            _ => quote!(<#ty as #k::Pack>::as_view(#b)),
        }
    }

    /// The owned value of a data field from its view expression.
    fn unpack(&self, f: &Field, view: Tokens) -> Tokens {
        let k = &self.krate;
        let ty = &f.ty;
        match f.kind {
            Kind::Compact(_) => view,
            _ => quote!(<#ty as #k::Pack>::unpack(#view)),
        }
    }

    // -----------------------------------------------------------------------------------------------------
    // derive(Pack)
    // -----------------------------------------------------------------------------------------------------

    fn pack(&self) -> Result<Tokens> {
        let k = &self.krate;
        let name = &self.name;
        let has_fields = self.variants.iter().any(|v| !v.fields.is_empty());
        let size = self.size(true);
        let all = |_: &Field| true;
        let r = quote!(__r);
        let tag = if self.is_enum { quote!(__r.u8()) } else { Tokens::new() };

        // A type whose size is known is skipped in one step; the `match` is on a constant.
        let field_skip = self.by_tag(tag.clone(), |v| v.fields.iter().map(|f| self.skip(f)).collect());
        let skip = quote! {
            match <Self as #k::Pack>::SIZE {
                ::core::option::Option::Some(__n) => { __r.bytes(__n); }
                ::core::option::Option::None => { #field_skip }
            }
        };

        if self.copy {
            // The type is its own view.
            let pack = self.by_value(quote!(__v), name, all, |v, put_tag| {
                let writes = v.fields.iter().map(|f| self.write(f, f.bind.to_token_stream()));
                quote!(#put_tag #(#writes)*)
            });
            let view = self.by_tag(tag, |v| {
                let reads = v.fields.iter().map(|f| {
                    let b = &f.bind;
                    let e = self.read(f, &r);
                    quote!(let #b = #e;)
                });
                let make = v.construct(name, |f| f.bind.to_token_stream());
                quote!(#(#reads)* #make)
            });
            // Every field must be its own view too, or the type could not be handed out by value.
            let checks = self.variants.iter().flat_map(|v| &v.fields).filter(|f| f.kind == Kind::Data).map(|f| {
                let ty = &f.ty;
                quote_spanned!(f.ty_span=> __own_view::<#ty>();)
            });
            return Ok(quote! {
                #[automatically_derived]
                impl #k::Pack for #name {
                    type View<'a> = #name;
                    const SIZE: ::core::option::Option<usize> = #size;
                    #[inline]
                    fn as_view(&self) -> #name { *self }
                    #[inline]
                    fn pack(__v: #name, __w: &mut #k::Writer<'_>) { #pack }
                    #[inline(always)]
                    fn view<'a>(__r: &mut #k::Reader<'a>) -> #name { #view }
                    #[inline]
                    fn unpack(__v: #name) -> #name { __v }
                    #[inline]
                    fn skip(__r: &mut #k::Reader<'_>) { #skip }
                    #[inline]
                    fn shorten<'s, 'l: 's>(__v: #name) -> #name { __v }
                }
                const _: () = {
                    // `#[varenum(copy)]`: every field's view must be the field type itself.
                    fn __own_view<F: for<'a> #k::Pack<View<'a> = F>>() {}
                    fn __copy_fields() { #(#checks)* }
                };
            });
        }

        let view_ty = &self.view;
        let lt = |l: Tokens| if has_fields { quote!(<#l>) } else { Tokens::new() };
        let (lt_anon, lt_a, lt_s, lt_l) = (lt(quote!('_)), lt(quote!('a)), lt(quote!('s)), lt(quote!('l)));
        let define = self.define(
            view_ty,
            has_fields,
            quote!(#[derive(::core::clone::Clone, ::core::marker::Copy, ::core::fmt::Debug, ::core::cmp::PartialEq)]),
            "Borrowed view",
            |f| {
                let ty = &f.ty;
                quote_spanned!(f.ty_span=> <#ty as #k::Pack>::View<'a>)
            },
        );
        let as_view = self.by_value(quote!(self), name, all, |v, _| v.construct(view_ty, |f| self.as_view(f)));
        let pack = self.by_value(quote!(__v), view_ty, all, |v, put_tag| {
            let writes = v.fields.iter().map(|f| self.write(f, f.bind.to_token_stream()));
            quote!(#put_tag #(#writes)*)
        });
        let view = self.by_tag(tag, |v| {
            let reads = v.fields.iter().map(|f| {
                let b = &f.bind;
                let e = self.read(f, &r);
                quote!(let #b = #e;)
            });
            let make = v.construct(view_ty, |f| f.bind.to_token_stream());
            quote!(#(#reads)* #make)
        });
        let unpack = self.by_value(quote!(__v), view_ty, all, |v, _| {
            v.construct(name, |f| self.unpack(f, f.bind.to_token_stream()))
        });
        let shorten = self.by_value(quote!(__v), view_ty, all, |v, _| {
            v.construct(view_ty, |f| {
                let ty = &f.ty;
                let b = &f.bind;
                match f.kind {
                    Kind::Compact(_) => quote!(#b),
                    _ => quote!(<#ty as #k::Pack>::shorten(#b)),
                }
            })
        });
        Ok(quote! {
            #define
            #[automatically_derived]
            impl #k::Pack for #name {
                type View<'a> = #view_ty #lt_a;
                const SIZE: ::core::option::Option<usize> = #size;
                #[inline]
                fn as_view(&self) -> #view_ty #lt_anon { #as_view }
                #[inline]
                fn pack(__v: #view_ty #lt_anon, __w: &mut #k::Writer<'_>) { #pack }
                #[inline(always)]
                fn view<'a>(__r: &mut #k::Reader<'a>) -> #view_ty #lt_a { #view }
                #[inline]
                fn unpack(__v: #view_ty #lt_anon) -> #name { #unpack }
                #[inline]
                fn skip(__r: &mut #k::Reader<'_>) { #skip }
                #[inline]
                fn shorten<'s, 'l: 's>(__v: #view_ty #lt_l) -> #view_ty #lt_s { #shorten }
            }
        })
    }

    // -----------------------------------------------------------------------------------------------------
    // derive(TreeNode)
    // -----------------------------------------------------------------------------------------------------

    fn tree_node(&self) -> Result<Tokens> {
        let k = &self.krate;
        let name = &self.name;
        // The fallback leaf: a variant with no children at all if there is one, else one without `Box<Self>`.
        let leaf = self
            .variants
            .iter()
            .find(|v| v.is_childless())
            .or_else(|| self.variants.iter().find(|v| !v.has(Kind::Child)));
        let Some(leaf) = leaf else {
            return Err(Error::new(
                name.span(),
                "`derive(TreeNode)` needs a leaf: a variant (or the struct itself) with no `Box<Self>` field",
            ));
        };
        let (view_ty, new_ty) = (&self.view, &self.new);
        let view_lt = self.variants.iter().any(|v| !v.fields.is_empty());
        let new_lt = self.variants.iter().flat_map(|v| &v.fields).any(|f| f.kind != Kind::Child && f.kind != Kind::OptChild);
        let lt = |on: bool, l: Tokens| if on { quote!(<#l>) } else { Tokens::new() };
        let (view_a, new_a, new_anon) = (lt(view_lt, quote!('a)), lt(new_lt, quote!('a)), lt(new_lt, quote!('_)));

        let data_view = |f: &Field| {
            let ty = &f.ty;
            quote_spanned!(f.ty_span=> <#ty as #k::Pack>::View<'a>)
        };
        let define_view = self.define(
            view_ty,
            view_lt,
            quote!(#[derive(::core::clone::Clone, ::core::marker::Copy, ::core::fmt::Debug, ::core::cmp::PartialEq)]),
            "Shallow view of one node",
            |f| match f.kind {
                Kind::Child => quote!(#k::NodeRef<'a, #name>),
                Kind::OptChild => quote!(::core::option::Option<#k::NodeRef<'a, #name>>),
                Kind::Kids => quote!(#k::Children<'a, #name>),
                Kind::Rows => quote!(#k::Rows<'a, #name>),
                _ => data_view(f),
            },
        );
        let define_new = self.define(
            new_ty,
            new_lt,
            quote!(#[derive(::core::clone::Clone, ::core::marker::Copy)]),
            "Builder input for one node",
            |f| match f.kind {
                Kind::Child => quote!(#k::NodeId),
                Kind::OptChild => quote!(::core::option::Option<#k::NodeId>),
                Kind::Kids => quote!(&'a [#k::NodeId]),
                Kind::Rows => quote!(&'a [::std::vec::Vec<#k::NodeId>]),
                _ => data_view(f),
            },
        );

        let is_data = |f: &Field| matches!(f.kind, Kind::Data | Kind::Compact(_));
        let is_child = |f: &Field| !is_data(f);
        let all = |_: &Field| true;
        let leaf_view_call = quote!(<#name as #k::TreeNode>::__leaf_view());
        let leaf_call = quote!(<#name as #k::TreeNode>::__leaf());
        let cr = quote!(__c.reader());
        let er = quote!(&mut __e);

        // __view
        let view = self.by_tag(quote!(__c.tag()), |v| {
            let reads = v.fields.iter().map(|f| {
                let b = &f.bind;
                match f.kind {
                    Kind::Child => quote!(let ::core::option::Option::Some(#b) = __c.child() else { return #leaf_view_call; };),
                    Kind::OptChild => quote!(let ::core::option::Option::Some(#b) = __c.opt_child() else { return #leaf_view_call; };),
                    Kind::Kids => quote!(let #b = __c.children();),
                    Kind::Rows => quote!(let #b = __c.rows();),
                    _ => {
                        let e = self.read(f, &cr);
                        quote!(let #b = #e;)
                    }
                }
            });
            let make = v.construct(view_ty, |f| f.bind.to_token_stream());
            quote!(#(#reads)* #make)
        });

        // __leaf_view / __leaf: the leaf variant decoded from an empty reader.
        let leaf_has_data = leaf.fields.iter().any(is_data);
        let empty = if leaf_has_data { quote!(let mut __e = #k::glue::empty();) } else { Tokens::new() };
        let leaf_view = leaf.construct(view_ty, |f| match f.kind {
            Kind::Child => quote!(#k::glue::no_node()),
            Kind::OptChild => quote!(::core::option::Option::None),
            Kind::Kids => quote!(<#k::Children<'a, #name> as ::core::default::Default>::default()),
            Kind::Rows => quote!(<#k::Rows<'a, #name> as ::core::default::Default>::default()),
            _ => self.read(f, &er),
        });
        let leaf_owned = leaf.construct(name, |f| match f.kind {
            Kind::Child => quote!(::std::boxed::Box::new(#leaf_call)),
            Kind::OptChild => quote!(::core::option::Option::None),
            Kind::Kids | Kind::Rows => quote!(::std::vec::Vec::new()),
            _ => self.unpack(f, self.read(f, &er)),
        });

        // __skip
        let tag_r = if self.is_enum { quote!(__r.u8()) } else { Tokens::new() };
        let skip = self.by_tag(tag_r, |v| v.fields.iter().map(|f| self.skip(f)).collect());

        // __build
        let build = self.by_tag(quote!(__c.tag()), |v| {
            let reads = v.fields.iter().map(|f| {
                let b = &f.bind;
                match f.kind {
                    Kind::Child => quote!(let ::core::option::Option::Some(#b) = __k.one() else { return #leaf_call; };),
                    Kind::OptChild => quote!(let ::core::option::Option::Some(#b) = __k.opt(__c) else { return #leaf_call; };),
                    Kind::Kids => quote!(let #b = __k.many(__c);),
                    Kind::Rows => quote!(let #b = __k.rows(__c);),
                    _ => {
                        let e = self.unpack(f, self.read(f, &cr));
                        quote!(let #b = #e;)
                    }
                }
            });
            let make = v.construct(name, |f| f.bind.to_token_stream());
            quote!(#(#reads)* #make)
        });

        // __new_kids / __new_data
        let new_kids = self.by_value(quote!(__n), new_ty, is_child, |v, _| {
            v.fields
                .iter()
                .map(|f| {
                    let b = &f.bind;
                    match f.kind {
                        Kind::Child => quote!(__k.one(#b);),
                        Kind::OptChild => quote!(__k.opt(#b);),
                        Kind::Kids => quote!(__k.many(#b);),
                        Kind::Rows => quote!(__k.rows(#b);),
                        _ => Tokens::new(),
                    }
                })
                .collect()
        });
        let not_child = |f: &Field| f.kind != Kind::Child;
        let new_data = self.by_value(quote!(__n), new_ty, not_child, |v, put_tag| {
            let writes = v.fields.iter().map(|f| {
                let b = &f.bind;
                match f.kind {
                    Kind::Child => Tokens::new(),
                    Kind::OptChild => quote!(#k::glue::put_present(__w, #b.is_some());),
                    Kind::Kids => quote!(#k::glue::put_count(__w, #b.len());),
                    Kind::Rows => quote!(#k::glue::put_rows(__w, #b);),
                    _ => self.write(f, b.to_token_stream()),
                }
            });
            quote!(#put_tag #(#writes)*)
        });

        // __own_kids / __own_data
        let own_kids = self.by_value(quote!(self), name, is_child, |v, _| {
            v.fields
                .iter()
                .map(|f| {
                    let b = &f.bind;
                    match f.kind {
                        Kind::Child => quote!(__k.push(&**#b);),
                        Kind::OptChild => quote!(__k.extend(#b.as_deref());),
                        Kind::Kids => quote!(__k.extend(#b.iter());),
                        Kind::Rows => quote!(__k.extend(#b.iter().flatten());),
                        _ => Tokens::new(),
                    }
                })
                .collect()
        });
        let own_data = self.by_value(quote!(self), name, not_child, |v, put_tag| {
            let writes = v.fields.iter().map(|f| {
                let b = &f.bind;
                match f.kind {
                    Kind::Child => Tokens::new(),
                    Kind::OptChild => quote!(#k::glue::put_present(__w, #b.is_some());),
                    Kind::Kids => quote!(#k::glue::put_count(__w, #b.len());),
                    Kind::Rows => quote!(#k::glue::put_rows(__w, #b);),
                    _ => self.write(f, self.as_view(f)),
                }
            });
            quote!(#put_tag #(#writes)*)
        });
        let _ = all;

        // Parameters that some shapes never touch get an underscore name, so no warning is generated.
        let any_child = self.variants.iter().flat_map(|v| &v.fields).any(is_child);
        let any_written = self.is_enum || self.variants.iter().flat_map(|v| &v.fields).any(not_child);
        let kids_param = if any_child { quote!(__k) } else { quote!(_) };
        let w_param = if any_written { quote!(__w) } else { quote!(_) };
        let build_kids = if self.variants.iter().flat_map(|v| &v.fields).any(is_child) { quote!(__k) } else { quote!(_) };
        let any_read = self.is_enum || self.variants.iter().any(|v| !v.fields.is_empty());
        let (view_c, build_c) = if any_read { (quote!(mut __c), quote!(__c)) } else { (quote!(_), quote!(_)) };
        let skip_r = if self.is_enum || self.variants.iter().flat_map(|v| &v.fields).any(not_child) { quote!(__r) } else { quote!(_) };

        Ok(quote! {
            #define_view
            #define_new
            #[automatically_derived]
            impl #k::TreeNode for #name {
                type View<'a> = #view_ty #view_a;
                type New<'a> = #new_ty #new_a;
                #[inline(always)]
                fn __view<'a>(#view_c: #k::glue::Cursor<'a, Self>) -> #view_ty #view_a { #view }
                #[inline]
                fn __leaf_view<'a>() -> #view_ty #view_a { #empty #leaf_view }
                fn __leaf() -> Self { #empty #leaf_owned }
                #[inline]
                fn __skip(#skip_r: &mut #k::Reader<'_>) { #skip }
                fn __build(#build_c: &mut #k::glue::Cursor<'_, Self>, #build_kids: &mut #k::glue::Built<'_, Self>) -> Self { #build }
                #[inline]
                fn __new_kids(__n: #new_ty #new_anon, #kids_param: &mut #k::glue::KidIds<'_>) { #new_kids }
                #[inline]
                fn __new_data(__n: #new_ty #new_anon, #w_param: &mut #k::Writer<'_>) { #new_data }
                #[inline]
                fn __own_kids<'v>(&'v self, #kids_param: &mut ::std::vec::Vec<&'v Self>) { #own_kids }
                #[inline]
                fn __own_data(&self, #w_param: &mut #k::Writer<'_>) { #own_data }
            }
        })
    }
}
