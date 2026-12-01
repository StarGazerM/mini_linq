(** Extraction of the certified interpreters.  Trusted: Rocq's extraction,
    the OCaml compiler and runtime, and the native-string realisation of
    [String.string] (ExtrOcamlNativeString). [Z] keeps its Rocq binary
    representation (no realisation). *)
From MiniLinq Require Import Certify Concrete.
From Stdlib Require Extraction ExtrOcamlBasic ExtrOcamlNativeString.
Extraction Language OCaml.
Set Warnings "-extraction-default-directory".
Extraction "certified" cq_answers ra_answers ra_validate debug_nfs.
