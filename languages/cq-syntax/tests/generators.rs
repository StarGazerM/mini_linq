use cq_syntax::algebra::Bind;
use quote::ToTokens;

#[test]
fn typed_generator_declares_its_item_not_its_iterator() {
    let generator: cq_syntax::For = syn::parse_quote!(for x: u32 in 0..*limit);
    let [(name, ty)] = &generator.binding().binding_types()[..] else { panic!() };
    assert_eq!(name, "x");
    assert_eq!(*ty, syn::parse_quote!(u32));
    assert_eq!(syn::parse2::<cq_syntax::For>(generator.to_token_stream()).unwrap(), generator);
}

#[test]
fn generator_and_bind_round_trip_preserve_kind() {
    let generator: cq_syntax::For = syn::parse_quote!(for (x, y) in pairs(seed));
    assert_eq!(
        syn::parse2::<cq_syntax::For>(generator.to_token_stream()).unwrap(),
        generator
    );
    assert!(generator.binding().annotation.is_none());
    for text in [
        "bind input with x = (value) scope [seed]",
        "bind input with for (x, y) = (pairs(seed)) scope [seed]",
    ] {
        let bind: Bind = syn::parse_str(text).unwrap();
        assert_eq!(bind.for_token.is_some(), text.contains("with for"));
        assert_eq!(syn::parse2::<Bind>(bind.to_token_stream()).unwrap(), bind);
    }
}


#[test]
fn occurrence_constants_round_trip_and_require_literal_values() {
    use cq_syntax::algebra::Rename;
    for text in [
        "rename R {a -> x} constants {b = 7, c = -2}",
        "rename R {} constants {a = true, b = \"fixed\"}",
        "rename R {a -> x}",
    ] {
        let rename: Rename = syn::parse_str(text).unwrap();
        if let Some(constants) = &rename.constants {
            constants.check().unwrap();
        }
        assert_eq!(
            syn::parse2::<Rename>(rename.to_token_stream()).unwrap(),
            rename
        );
    }
    for text in [
        "constants {}",
        "constants {a = x}",
        "constants {a = 7, a = 8}",
    ] {
        let constants: cq_syntax::algebra::OccurrenceConstants = syn::parse_str(text).unwrap();
        assert!(constants.check().is_err());
    }
    assert!(syn::parse_str::<Rename>("rename R {} constants {a = f()}").is_err());
}

#[test]
fn normalized_atoms_accept_literals_but_not_repeated_variables_or_expressions() {
    for text in ["R(x,7,-2)", "R(7,true,\"fixed\",7)", "R()"] {
        assert!(
            syn::parse_str::<cq_syntax::Atom>(text)
                .unwrap()
                .is_normalized()
        );
    }
    for text in ["R(x,x)", "R(x,_)", "R(x,f())"] {
        assert!(
            !syn::parse_str::<cq_syntax::Atom>(text)
                .unwrap()
                .is_normalized()
        );
    }
}
