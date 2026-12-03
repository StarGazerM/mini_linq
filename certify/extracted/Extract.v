(** Extraction of the certified interpreters.  Trusted: Rocq's extraction,
    the OCaml compiler and runtime, and the native-string realisation of
    [String.string] (ExtrOcamlNativeString). [Z] keeps its Rocq binary
    representation (no realisation). *)
From MiniLinq Require Import Certify Concrete SurfaceConcrete PhysicalValidate.
From MiniLinq Require Physical.
From MiniLinqParser Require Import Text Tokens PhysicalTokens SequenceTokens.
From Stdlib Require Extraction ExtrOcamlBasic ExtrOcamlNativeString.
Extraction Language OCaml.
Set Warnings "-extraction-default-directory".
Extraction "certified" cq_answers ra_answers ra_validate debug_nfs
  read_ra read_cq ra_validate_text validate_tokens
  normalize_surface ra_validate_surface
  read_ix read_physical Physical.erase ix_validate physical_validate exact_plan
  validate_physical_tokens
  grouped_nf validate_nform nform_answers normalize_any
  read_grade validate_sequence_tokens.
