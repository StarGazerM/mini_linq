(** Extraction of the run certificate checker.  Trusted: Rocq's extraction,
    the OCaml compiler and runtime, and the native-string realisation of
    [String.string] (ExtrOcamlNativeString), as for certify/extracted.
    [Z] keeps its Rocq binary representation. *)
From MiniLinqGpuCert Require Import RunCheck.
From MiniLinq Require Physical SequenceValidate RustFragment.
From MiniLinqParser Require Import Text.
From Stdlib Require Extraction ExtrOcamlBasic ExtrOcamlNativeString.
Extraction Language OCaml.
Set Warnings "-extraction-default-directory".
Extraction "gpucertified" check_run evaluate answers_same tuples_nodupb read_grade
  SequenceValidate.seq_validate RustFragment.concrete_host.
