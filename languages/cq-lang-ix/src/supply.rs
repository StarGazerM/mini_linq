use crate::{kw, Column};
use syn::{Token, parse::{Parse, ParseStream}};
use quote::{ToTokens, quote};

/// Statistics required by the summary bounds: lower bounds need a maximum,
/// upper bounds a minimum, and a two-sided window needs both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SummaryKind { Min, Max, MinMax }

impl Parse for SummaryKind {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let look = input.lookahead1();
        if look.peek(kw::min) { input.parse::<kw::min>()?; Ok(Self::Min) }
        else if look.peek(kw::max) { input.parse::<kw::max>()?; Ok(Self::Max) }
        else if look.peek(kw::minmax) { input.parse::<kw::minmax>()?; Ok(Self::MinMax) }
        else { Err(look.error()) }
    }
}
impl ToTokens for SummaryKind {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        tokens.extend(match self { Self::Min => quote!(min), Self::Max => quote!(max), Self::MinMax => quote!(minmax) });
    }
}

#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Summary {
    pub summary_token: kw::summary,
    pub column: Column,
    pub kind: SummaryKind,
}

#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub struct Ordered {
    pub ordered_token: kw::ordered,
    pub column: Column,
    #[syn(optional, peek = kw::summary)]
    pub summary: Option<Summary>,
}

#[derive(Clone, Debug, PartialEq, Eq, syn_derive::Parse, syn_derive::ToTokens)]
pub enum Supply {
    #[parse(peek = kw::stream)]
    Stream(kw::stream),
    #[parse(peek = Token![const])]
    Const(Token![const]),
    #[parse(peek = kw::ordered)]
    Ordered(Ordered),
}

/// Span-free descriptor identity in the sorted logical heading of the RHS.
/// Endpoint values and read protocol do not distinguish layout demands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SupplyKind {
    Stream,
    Const,
    Ordered { column: usize, summary: Option<(usize, SummaryKind)> },
}

impl Supply {
    pub fn kind(&self) -> SupplyKind {
        match self {
            Self::Stream(_) => SupplyKind::Stream,
            Self::Const(_) => SupplyKind::Const,
            Self::Ordered(o) => SupplyKind::Ordered {
                column: o.column.index as usize,
                summary: o.summary.as_ref().map(|s| (s.column.index as usize, s.kind)),
            },
        }
    }
}

impl From<SupplyKind> for Supply {
    fn from(kind: SupplyKind) -> Self {
        match kind {
            SupplyKind::Stream => Self::Stream(Default::default()),
            SupplyKind::Const => Self::Const(Default::default()),
            SupplyKind::Ordered { column, summary } => Self::Ordered(Ordered {
                ordered_token: Default::default(), column: column.into(),
                summary: summary.map(|(column, kind)| Summary {
                    summary_token: Default::default(), column: column.into(), kind,
                }),
            }),
        }
    }
}
