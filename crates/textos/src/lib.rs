//! `t!("o perfil {name} não existe")`: como `format!`, na língua que a pessoa escolheu. A frase em português é a chave.
//!
//! Uma tradução pode pôr os valores em outra ordem, por isso cada um precisa chegar separado do texto, e o `format!` não os entrega.

use proc_macro::TokenStream;
use quote::quote;
use syn::{parse::Parser, punctuated::Punctuated, Error, Expr, ExprAssign, ExprLit, Ident, Lit, Token};

#[proc_macro]
pub fn t(input: TokenStream) -> TokenStream {
    expand(input).unwrap_or_else(|e| e.to_compile_error().into())
}

fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let mut args = Punctuated::<Expr, Token![,]>::parse_terminated.parse(input)?.into_iter();
    // Vindo de outra macro, como a `bail!`, o texto chega dentro de um grupo invisível.
    let first = args.next().map(|e| if let Expr::Group(g) = e { *g.expr } else { e });
    let Some(Expr::Lit(ExprLit { lit: Lit::Str(text), .. })) = first else {
        return Err(Error::new(proc_macro2::Span::call_site(), "o texto precisa estar escrito aqui mesmo"));
    };
    let (mut plain, mut named) = (vec![], vec![]);
    for a in args {
        match a {
            Expr::Assign(ExprAssign { left, right, .. }) => named.push((syn::parse2::<Ident>(quote!(#left))?, *right)),
            other => plain.push(other),
        }
    }
    let (mut values, mut next) = (vec![], 0);
    for (name, spec) in places(&text.value()) {
        let (key, value) = if name.is_empty() || name.chars().all(|c| c.is_ascii_digit()) {
            let i = name.parse().unwrap_or_else(|_| { next += 1; next - 1 });
            let value = plain.get(i).ok_or_else(|| Error::new(text.span(), format!("falta o valor {i}")))?;
            (i.to_string(), quote!(#value))
        } else {
            let id = Ident::new(&name, text.span());
            let given = named.iter().find(|(n, _)| *n == id).map(|(_, v)| quote!(#v));
            (name, given.unwrap_or(quote!(#id)))
        };
        // Só os erros são escritos com `:#`: cada causa vem depois dos dois-pontos da língua.
        values.push(if spec == ":#" {
            quote!((#key, ::colmeia_core::lang::chain(&#value)))
        } else {
            let how = syn::LitStr::new(&format!("{{{spec}}}"), text.span());
            quote!((#key, ::std::format!(#how, #value)))
        });
    }
    Ok(if values.is_empty() {
        quote!(::colmeia_core::lang::say(#text))
    } else {
        quote!(::colmeia_core::lang::fill(#text, &[#(#values),*]))
    }
    .into())
}

/// O nome e o formato de cada `{nome:formato}`, na ordem. `{{` e `}}` são chaves de verdade.
fn places(text: &str) -> Vec<(String, String)> {
    let (mut found, mut rest) = (vec![], text);
    while let Some(i) = rest.find(['{', '}']) {
        if rest[i..].starts_with("{{") || rest[i..].starts_with("}}") {
            rest = &rest[i + 2..];
            continue;
        }
        let Some(end) = rest[i..].find('}') else { break };
        let inside = &rest[i + 1..i + end];
        let (name, spec) = inside.split_once(':').map_or((inside, String::new()), |(n, s)| (n, format!(":{s}")));
        found.push((name.trim().to_string(), spec));
        rest = &rest[i + end + 1..];
    }
    found
}
