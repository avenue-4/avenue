//! Proc macros of the port's plumbing (.tasks/drafts/macros-design.md). Nothing here is game
//! behaviour: `#[fakeable]` only adds test fakes next to an interface trait.

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote};
use syn::{
    FnArg, GenericParam, Ident, ItemTrait, Pat, PatIdent, PatType, TraitItem, TraitItemFn, Type, parse_macro_input,
};

/// `#[av_derive::fakeable]` on an interface trait `IFoo` adds, under
/// `#[cfg(any(test, feature = "fakes"))]`:
///
/// - `trait FakeIFoo: <IFoo's supertraits>` with every method of `IFoo`: a required method
///   defaults to `unreachable!("fake IFoo::method")`, a default-bodied one keeps the interface's
///   body;
/// - `impl<F: FakeIFoo + ?Sized> IFoo for F`, forwarding each method to `FakeIFoo`.
///
/// A test fake then writes only what it uses:
///
/// ```ignore
/// struct FakeCity { om: Option<Rc<dyn ISC4OccupantManager>> }
/// impl Object for FakeCity {}
/// impl FakeCityInterface for FakeCity {
///     fn get_occupant_manager(&self) -> Option<Rc<dyn ISC4OccupantManager>> { self.om.clone() }
/// }
/// ```
///
/// **Default bodies.** A fake that does not write a default-bodied method gets the interface's
/// body; one that writes it overrides it. Inside the copied body `self.m()` is `FakeIFoo::m`
/// (the where-clause candidate), which the blanket impl makes the same method as `IFoo::m`, so
/// the default sees the fake's overrides as the interface's default would. A trait with
/// associated types or consts is rejected.
///
/// **Supertraits.** `FakeIFoo` has `IFoo`'s supertraits. When a supertrait is fakeable itself,
/// a fake implements both fakes (`impl FakeSuper for X {..}`, `impl FakeSub for X {..}`), each
/// with only the methods the test uses; `Object` has defaults (`impl Object for X {}`).
///
/// **`#[av_derive::fakeable(no_blanket)]`**, for a generic trait another crate implements
/// generically (`impl<T> SimGridInterface<T> for SimGrid<T>` in av_lib, which the blanket impl
/// overlaps: a downstream crate may implement `FakeIFoo<Local>` for `SimGrid<Local>`). No
/// blanket impl; an exported `fake_impl_IFoo!([generics] Type)` writes the forwarding
/// `impl<generics> IFoo<..> for Type` of one fake type instead. The generics use the trait's own
/// parameter names, and the trait, its fake and the types of its signatures are in scope at the
/// call:
///
/// ```ignore
/// impl<T: Copy> FakeSimGridInterface<T> for FakeGrid<T> { fn get_tract_size(&self) -> i32 { 4 } }
/// av_api::fake_impl_SimGridInterface!([T: Copy] FakeGrid<T>);
/// ```
///
/// The crate of the trait declares the `fakes` feature; the crates whose tests use the fakes
/// enable it in their dev-dependencies.
#[proc_macro_attribute]
pub fn fakeable(attr: TokenStream, item: TokenStream) -> TokenStream {
    let no_blanket = match attr.to_string().trim() {
        "" => false,
        "no_blanket" => true,
        other => {
            let msg = format!("#[fakeable]: unknown argument `{other}` (only `no_blanket`)");
            return syn::Error::new(Span::call_site(), msg).to_compile_error().into();
        }
    };
    let tr = parse_macro_input!(item as ItemTrait);
    match expand(&tr, no_blanket) {
        Ok(extra) => quote! { #tr #extra }.into(),
        Err(e) => {
            let e = e.to_compile_error();
            quote! { #tr #e }.into()
        }
    }
}

fn expand(tr: &ItemTrait, no_blanket: bool) -> syn::Result<TokenStream2> {
    let name = &tr.ident;
    let fake = format_ident!("Fake{}", name);
    let vis = &tr.vis;
    let supers = &tr.supertraits;
    let colon = if supers.is_empty() { quote!() } else { quote!(:) };
    let (_, ty_g, where_g) = tr.generics.split_for_impl();
    let tparams = &tr.generics.params;

    // the forwarders' receiver type: the blanket's `__F`, or the type `fake_impl_IFoo!` is given
    let self_ty = if no_blanket { quote!(Self) } else { quote!(__F) };
    let mut fake_items = Vec::new();
    let mut fwd_items = Vec::new();
    for it in &tr.items {
        match it {
            TraitItem::Fn(f) => {
                let (d, w) = method(name, &quote!(#fake #ty_g), &self_ty, f);
                fake_items.push(d);
                fwd_items.push(w);
            }
            TraitItem::Macro(_) | TraitItem::Verbatim(_) => {}
            TraitItem::Type(t) => {
                return Err(syn::Error::new_spanned(t, "#[fakeable]: associated types are not supported"));
            }
            TraitItem::Const(c) => {
                return Err(syn::Error::new_spanned(c, "#[fakeable]: associated consts are not supported"));
            }
            other => return Err(syn::Error::new_spanned(other, "#[fakeable]: unsupported trait item")),
        }
    }
    let doc = format!(
        "Test fake of [`{name}`] (`#[av_derive::fakeable]`): every required method defaults to \
         `unreachable!`, every default-bodied one to the interface's body; a fake overrides only \
         what its test uses."
    );
    let fake_trait = quote! {
        #[cfg(any(test, feature = "fakes"))]
        #[doc = #doc]
        #[allow(clippy::all)]
        #vis trait #fake #ty_g #colon #supers #where_g {
            #(#fake_items)*
        }
    };
    if no_blanket {
        let mac = format_ident!("fake_impl_{}", name);
        let mdoc = format!(
            "`{mac}!([generics] Type)`: the forwarding `impl {name}` of one fake type over its \
             `{fake}` (`#[av_derive::fakeable(no_blanket)]`)."
        );
        return Ok(quote! {
            #fake_trait
            #[cfg(any(test, feature = "fakes"))]
            #[doc = #mdoc]
            #[macro_export]
            macro_rules! #mac {
                ([$($g:tt)*] $ty:ty) => {
                    #[allow(clippy::all)]
                    impl<$($g)*> #name #ty_g for $ty #where_g {
                        #(#fwd_items)*
                    }
                };
            }
        });
    }
    let blanket_params = if tparams.is_empty() {
        quote!(__F: #fake #ty_g + ?Sized)
    } else {
        quote!(#tparams, __F: #fake #ty_g + ?Sized)
    };
    Ok(quote! {
        #fake_trait
        #[cfg(any(test, feature = "fakes"))]
        #[allow(clippy::all)]
        impl<#blanket_params> #name #ty_g for __F #where_g {
            #(#fwd_items)*
        }
    })
}

/// The `FakeIFoo` method (its default) and the forwarding method of the blanket impl.
fn method(tr: &Ident, fake_ty: &TokenStream2, self_ty: &TokenStream2, f: &TraitItemFn) -> (TokenStream2, TokenStream2) {
    let mut sig = f.sig.clone();
    let mname = &sig.ident;
    let mut args = Vec::new();
    let mut has_impl_arg = false;
    for (i, a) in sig.inputs.iter_mut().enumerate() {
        if let FnArg::Typed(PatType { pat, ty, .. }) = a {
            let id = format_ident!("__a{}", i);
            **pat =
                Pat::Ident(PatIdent { attrs: vec![], by_ref: None, mutability: None, ident: id.clone(), subpat: None });
            if matches!(**ty, Type::ImplTrait(_)) {
                has_impl_arg = true;
            }
            args.push(id);
        }
    }
    let types: Vec<_> = sig
        .generics
        .params
        .iter()
        .filter_map(|g| match g {
            GenericParam::Type(t) => Some(t.ident.clone()),
            GenericParam::Const(c) => Some(c.ident.clone()),
            GenericParam::Lifetime(_) => None,
        })
        .collect();
    let turbofish = if types.is_empty() || has_impl_arg { quote!() } else { quote!(::<#(#types),*>) };
    let recv = if sig.receiver().is_some() { quote!(self,) } else { quote!() };
    let msg = format!("fake {tr}::{mname}");
    let body = if sig.unsafety.is_some() {
        quote!(unsafe { <#self_ty as #fake_ty>::#mname #turbofish(#recv #(#args),*) })
    } else {
        quote!(<#self_ty as #fake_ty>::#mname #turbofish(#recv #(#args),*))
    };
    let attrs: Vec<_> = f.attrs.iter().filter(|a| !a.path().is_ident("doc")).collect();
    // A required method defaults to `unreachable!`; a default-bodied one keeps the interface's
    // body, with the trait's own parameter names (`f.sig`, not the renamed `sig`).
    let fake_item = match &f.default {
        None => quote! { #(#attrs)* #sig { unreachable!(#msg) } },
        Some(block) => {
            let osig = &f.sig;
            quote! { #(#attrs)* #osig #block }
        }
    };
    (fake_item, quote! { #[inline] #(#attrs)* #sig { #body } })
}

/// `include_from_manifest_dir!("/../test_fakes/fakes/", "cIFoo", ".rs")` is
/// `include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../test_fakes/fakes/", "cIFoo", ".rs"))` without the `env!`.
///
/// Why (build speed, not behaviour): `env!("CARGO_MANIFEST_DIR")` puts the absolute worktree path in the
/// compile's env-dep list, and kache (the shared compiler cache) keeps that variable absolute in its key, so
/// every test target that used it missed the cache in every new worktree. Here the directory is read when the
/// macro expands (rustc's own environment, where cargo sets it to the crate being compiled) and only names the
/// file to include: the included file is still a tracked source (dep-info), and nothing path-dependent reaches
/// the compiled output (spans are remapped). The arguments are plain string literals, concatenated.
#[proc_macro]
pub fn include_from_manifest_dir(input: TokenStream) -> TokenStream {
    match manifest_relative(input, std::env::var("CARGO_MANIFEST_DIR").ok()) {
        Ok(path) => quote! { include!(#path); }.into(),
        Err(e) => quote! { compile_error!(#e); }.into(),
    }
}

/// The path `include_from_manifest_dir!` includes: `dir` followed by the concatenated literals of `input`.
fn manifest_relative(input: TokenStream, dir: Option<String>) -> Result<String, String> {
    fn lits(ts: TokenStream, out: &mut String) -> Result<(), String> {
        for tt in ts {
            match tt {
                proc_macro::TokenTree::Literal(l) => {
                    let s = l.to_string();
                    let inner = s
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .filter(|s| !s.contains('\\') && !s.contains('"'))
                        .ok_or_else(|| {
                            format!("include_from_manifest_dir!: expected a plain string literal, got {s}")
                        })?;
                    out.push_str(inner);
                }
                // `$name:literal` from a macro_rules caller may arrive in an invisible group.
                proc_macro::TokenTree::Group(g) if g.delimiter() == proc_macro::Delimiter::None => {
                    lits(g.stream(), out)?;
                }
                proc_macro::TokenTree::Punct(p) if p.as_char() == ',' => {}
                other => return Err(format!("include_from_manifest_dir!: unexpected `{other}`")),
            }
        }
        Ok(())
    }
    let mut rel = String::new();
    lits(input, &mut rel)?;
    let dir = dir.ok_or("include_from_manifest_dir!: CARGO_MANIFEST_DIR is not set (not built by cargo?)")?;
    Ok(format!("{dir}{rel}"))
}
