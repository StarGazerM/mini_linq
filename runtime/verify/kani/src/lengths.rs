//! Inputs of every length up to a bound, one harness per length, and slice
//! comparisons that stay cheap for CBMC.
//!
//! CBMC handles a vector whose length is symbolic badly (a symbolic-size copy
//! per clone or collect), so each harness runs its law over a fixed-size
//! symbolic array, and the bound of a law is the largest length listed:
//!
//! ```ignore
//! per_length!(#[attr] law { law_len0 = 0 @ 2, law_len1 = 1 @ 3 });
//! per_length!(#[attr] law<T> { law_len0 = 0 @ 2, law_len1 = 1 @ 3 });
//! ```
//! defines `law_len0` running `law::<0>()` (or `law::<T, 0>()`) with loop
//! unwinding bound 2, and so on.
macro_rules! per_length {
    ($(#[$attr:meta])* $law:ident<$pre:tt>
        { $($name:ident = $len:literal @ $unwind:literal),* $(,)? }) => {
        per_length!(@each [$(#[$attr])*] [$pre] $law { $($name = $len @ $unwind),* });
    };
    ($(#[$attr:meta])* $law:ident { $($name:ident = $len:literal @ $unwind:literal),* $(,)? }) => {
        per_length!(@each [$(#[$attr])*] [] $law { $($name = $len @ $unwind),* });
    };
    (@each [$($attrs:tt)*] [$($pre:tt)?] $law:ident { $name:ident = $len:literal @ $unwind:literal
        $(, $rest:ident = $rest_len:literal @ $rest_unwind:literal)* }) => {
        #[kani::proof]
        #[kani::unwind($unwind)]
        $($attrs)*
        fn $name() {
            $law::<$($pre,)? $len>();
        }
        per_length!(@each [$($attrs)*] [$($pre)?] $law { $($rest = $rest_len @ $rest_unwind),* });
    };
    (@each [$($attrs:tt)*] [$($pre:tt)?] $law:ident { }) => {};
}
pub(crate) use per_length;

/// Element-wise slice equality. `==` on integer slices compiles to `memcmp`
/// (and `contains` on byte slices to `memchr`), which CBMC unrolls byte by
/// byte over a symbolic length; harness oracles use these loops instead.
pub(crate) fn same<T: PartialEq>(left: &[T], right: &[T]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| a == b)
}

pub(crate) fn has<T: PartialEq>(slice: &[T], value: &T) -> bool {
    slice.iter().any(|item| item == value)
}
