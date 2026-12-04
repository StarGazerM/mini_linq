(* certify eval-cq FILE | certify eval-ra FILE | certify ra-validate CQ_FILE RA_FILE

   Reads one case (certify/FORMAT.md), runs the extracted interpreter and
   prints the answer set, one tuple per line, sorted and without duplicates.
   Exit status: 0 answers printed; 2 usage; 3 the interpreter returned no
   answer (malformed input or a Rust evaluation outside the totality
   premise); 4 the input could not be read.

   ra-validate runs the extracted validator (theories/Concrete.v,
   [ra_validate_sound]). Exit status: 0 accepted; 1 rejected, with the
   reason on stderr; 2 usage or malformed input.

   nf CQ_FILE RA_FILE prints the two normal forms ra-validate compares
   (diagnostic, [Concrete.debug_nfs]; not part of any theorem).

   Token text (the observer's stringify! payload, parser/README in
   certify/README.md "Token text"): the reading is the extracted
   [Text.read_ra] (lexer, verified Menhir parser, raw-syntax reading).
   ra-validate-tokens CQ_TOKENS RA_TOKENS validates a real compile from its two
   payload texts ([Tokens.validate_tokens_sound]: reading, verified
   normalisation of the surface CQ, verified validation).  Exit status: 0
   accepted; 1 rejected; 2 usage or unreadable input; 3 a payload is out of
   the fragment, with the reason on stderr.
   ra-validate-text CQ_FILE RA_TOKENS validates the RA′ token text against a
   CQ_NF document ([Text.ra_validate_text_sound]).  Exit status: 0 accepted;
   1 rejected; 2 usage or unreadable input; 3 the token text is out of the
   fragment, with the reason on stderr.
   read-text (cq | ra | ix | physical) TOKENS (diagnostic) exits 0 when the
   token text reads in the fragment and 3 when it does not.
   physical-validate-tokens CQ_TOKENS RA_TOKENS IX_TOKENS PHYSICAL_TOKENS
   validates one queue of a real compile down to Physical from its four
   payload texts (the cq, relational_plan, index_requirements and physical
   boundaries; [PhysicalTokens.validate_physical_tokens_sound]).  Exit
   status as ra-validate-tokens; on acceptance stdout says, per stage below
   RA′, whether the stage's RA′ program is syntactically its input's
   ("exact") or only has equivalent normal forms ("normal forms";
   diagnostic, [PhysicalValidate.exact_plan]).
   sequence-validate-tokens CQ_TOKENS RA_TOKENS IX_TOKENS PHYSICAL_TOKENS GRADE_TOKENS
   validates the queue as physical-validate-tokens and then the graded
   Sequence stack of the grade boundary: Structures against the observed
   Physical, Sequence against the stack's Physical
   ([SequenceTokens.validate_sequence_tokens_sound]).  Exit status as
   ra-validate-tokens.
   ra-text-check RA_TOKENS RA_FILE (diagnostic) exits 0 when the token text
   reads as the same plan as the S-expression document, 1 when it does not,
   3 when the token text is out of the fragment. *)

module C = Certified

let read_file path =
  let ic = open_in_bin path in
  Fun.protect ~finally:(fun () -> close_in ic) (fun () -> really_input_string ic (in_channel_length ic))

let print_answers = function
  | None ->
      prerr_endline "certify: no answer (malformed input or a premise violation)";
      exit 3
  | Some tuples ->
      tuples
      |> List.map (fun t -> "(" ^ String.concat " " (List.map Decode.string_of_value t) ^ ")")
      |> List.sort_uniq compare
      |> List.iter print_endline

(* A CQ_NF document: plain, or with its group record (FORMAT.md). *)
let nform_of decls fields =
  let q = { C.decls = decls; query_of = Decode.query fields } in
  match Decode.group_record fields with
  | None -> C.NPlain q
  | Some (valuation, keys, aggs) -> (
      match C.grouped_nf q valuation keys aggs with
      | Some n -> n
      | None -> raise (Sexp.Error "group keys or arguments outside the valuation and captures"))

let query_fields = function
  | [ Sexp.List (Sexp.Atom "query" :: fields) ] -> fields
  | _ -> raise (Sexp.Error "expected (program (query ...))")

let run kind path =
  let case =
    try Decode.case kind (Sexp.parse (read_file path)) with
    | Sexp.Error m ->
        Printf.eprintf "certify: %s: %s\n" path m;
        exit 4
    | Sys_error m ->
        Printf.eprintf "certify: %s\n" m;
        exit 4
  in
  try
    match kind with
    | "cq" ->
        let n = nform_of case.decls (query_fields case.program) in
        print_answers (C.nform_answers case.db n case.params)
    | _ ->
        let p = Decode.plan case.decls (match case.program with
            | [ Sexp.List (Sexp.Atom "plan" :: fields) ] -> fields
            | _ -> raise (Sexp.Error "expected (program (plan ...))")) in
        print_answers (C.ra_answers p case.db case.params)
  with Sexp.Error m ->
    Printf.eprintf "certify: %s: %s\n" path m;
    exit 4

let validate cq_path ra_path =
  let load kind path =
    try Decode.case kind (Sexp.parse (read_file path)) with
    | Sexp.Error m ->
        Printf.eprintf "certify: %s: %s\n" path m;
        exit 2
    | Sys_error m ->
        Printf.eprintf "certify: %s\n" m;
        exit 2
  in
  let cq_case = load "cq" cq_path and ra_case = load "ra" ra_path in
  let verdict =
    try
      let n = nform_of cq_case.decls (query_fields cq_case.program) in
      let p = Decode.plan ra_case.decls (match ra_case.program with
          | [ Sexp.List (Sexp.Atom "plan" :: fields) ] -> fields
          | _ -> raise (Sexp.Error "expected (program (plan ...))")) in
      C.validate_nform n p
    with Sexp.Error m ->
      Printf.eprintf "certify: malformed input: %s\n" m;
      exit 2
  in
  match verdict with
  | None -> print_endline "accepted"
  | Some reason ->
      Printf.eprintf "certify: rejected: %s\n" reason;
      exit 1

let load_text path =
  try read_file path with Sys_error m ->
    Printf.eprintf "certify: %s\n" m;
    exit 2

let out_of_fragment path reason =
  Printf.eprintf "certify: %s: out of fragment: %s\n" path reason;
  exit 3

(* The CQ_NF program of a (cq ...) document. *)
let load_query path =
  try
    let case = Decode.case "cq" (Sexp.parse (read_file path)) in
    let q = Decode.query (match case.program with
        | [ Sexp.List (Sexp.Atom "query" :: fields) ] -> fields
        | _ -> raise (Sexp.Error "expected (program (query ...))")) in
    { C.decls = case.decls; query_of = q }
  with
  | Sexp.Error m ->
      Printf.eprintf "certify: %s: %s\n" path m;
      exit 2
  | Sys_error m ->
      Printf.eprintf "certify: %s\n" m;
      exit 2

let print_verdict = function
  | None -> print_endline "accepted"
  | Some reason ->
      Printf.eprintf "certify: rejected: %s\n" reason;
      exit 1

let validate_text cq_path ra_tokens =
  let q = load_query cq_path in
  match C.ra_validate_text q (load_text ra_tokens) with
  | C.Inr reason -> out_of_fragment ra_tokens reason
  | C.Inl verdict -> print_verdict verdict

let ra_text_check ra_tokens ra_path =
  match C.read_ra (load_text ra_tokens) with
  | C.Inr reason -> out_of_fragment ra_tokens reason
  | C.Inl p ->
      let case =
        try Decode.case "ra" (Sexp.parse (read_file ra_path)) with Sexp.Error m ->
          Printf.eprintf "certify: %s: %s\n" ra_path m;
          exit 2
      in
      let expected = Decode.plan case.decls (match case.program with
          | [ Sexp.List (Sexp.Atom "plan" :: fields) ] -> fields
          | _ -> raise (Sexp.Error "expected (program (plan ...))")) in
      if p = expected then print_endline "equal"
      else begin
        prerr_endline "certify: the token text and the document read as different plans";
        exit 1
      end

let validate_tokens cq_tokens ra_tokens =
  let cq = load_text cq_tokens and ra = load_text ra_tokens in
  match C.validate_tokens cq ra with
  | C.Inr reason -> Printf.eprintf "certify: out of fragment: %s\n" reason; exit 3
  | C.Inl verdict -> print_verdict verdict

let validate_physical_tokens cq_tokens ra_tokens ix_tokens ph_tokens =
  let cq = load_text cq_tokens and ra = load_text ra_tokens
  and ix = load_text ix_tokens and ph = load_text ph_tokens in
  match C.validate_physical_tokens cq ra ix ph with
  | C.Inr reason -> Printf.eprintf "certify: out of fragment: %s\n" reason; exit 3
  | C.Inl (Some reason) -> Printf.eprintf "certify: rejected: %s\n" reason; exit 1
  | C.Inl None ->
      (* Diagnostic only: which acceptance path each stage took. *)
      let path a b = if C.exact_plan a b then "exact" else "normal forms" in
      (match C.read_ra ra, C.read_ix ix, C.read_physical ph with
       | C.Inl p, C.Inl x, C.Inl e ->
           Printf.printf "accepted: index_requirements %s; physical %s\n"
             (path p x.C.ix_plan) (path x.C.ix_plan (C.erase e))
       | _ -> print_endline "accepted")

let validate_sequence_tokens cq_tokens ra_tokens ix_tokens ph_tokens gr_tokens =
  let cq = load_text cq_tokens and ra = load_text ra_tokens and ix = load_text ix_tokens
  and ph = load_text ph_tokens and gr = load_text gr_tokens in
  match C.validate_sequence_tokens cq ra ix ph gr with
  | C.Inr reason -> Printf.eprintf "certify: out of fragment: %s\n" reason; exit 3
  | C.Inl (Some reason) -> Printf.eprintf "certify: rejected: %s\n" reason; exit 1
  | C.Inl None -> print_endline "accepted"

let read_text kind path =
  let text = load_text path in
  let ok = function C.Inl _ -> None | C.Inr m -> Some m in
  let reason = match kind with
    | "cq" -> ok (C.read_cq text)
    | "ix" -> ok (C.read_ix text)
    | "physical" -> ok (C.read_physical text)
    | _ -> ok (C.read_ra text) in
  match reason with
  | None -> print_endline "read"
  | Some m -> out_of_fragment path m

(* Diagnostics: the normal forms compared by ra-validate. *)
let rec int_of_nat = function C.O -> 0 | C.S n -> 1 + int_of_nat n

let show_term = function
  | C.TVar x -> x
  | C.TLit v -> Decode.string_of_value v
  | C.TClosed _ -> "<closed>"

let rec show_cons = function
  | C.Compare (a, _, b) -> "cmp(" ^ show_term a ^ "," ^ show_term b ^ ")"
  | C.Between (a, b, c) -> "between(" ^ String.concat "," (List.map show_term [ a; b; c ]) ^ ")"
  | C.Member (a, _) -> "member(" ^ show_term a ^ ")"
  | C.Or ds -> "or(" ^ String.concat "|" (List.map (fun d -> String.concat "&" (List.map show_cons d)) ds) ^ ")"

let show_env env =
  String.concat "," (List.map (fun (x, s) -> x ^ "=" ^ (match s with C.SVar v -> v | C.SHost -> "host")) env)

let rec show_disj ind (C.Disj (atoms, conds, head)) =
  let atom (a : (_, _) C.atom) =
    a.C.a_rel ^ "(" ^ String.concat "," (List.map (fun (i, v) -> string_of_int (int_of_nat i) ^ ":" ^ v) a.C.a_args)
    ^ (if a.C.a_consts = [] then "" else " +consts") ^ ")" in
  let cond = function
    | C.CEq0 (x, y) -> x ^ "=" ^ y
    | C.CLit (x, v) -> x ^ "=" ^ Decode.string_of_value v
    | C.CDef x -> "def " ^ x
    | C.CCons c -> show_cons c
    | C.CTest (_, env) -> "test[" ^ show_env env ^ "]"
    | C.CLet (x, _, env) -> "let " ^ x ^ "[" ^ show_env env ^ "]"
    | C.CFor (x, _, env) -> "for " ^ x ^ "[" ^ show_env env ^ "]"
    | C.CNeg (n, pairs) ->
        "not[" ^ String.concat "," (List.map (fun (x, o) -> x ^ "~" ^ Option.value o ~default:"_") pairs) ^ "]\n"
        ^ String.concat "\n" (List.map (show_disj (ind ^ "    ")) n) in
  ind ^ "head " ^ String.concat "," (List.map (fun (x, v) -> x ^ "=" ^ v) head) ^ "\n"
  ^ ind ^ "  " ^ String.concat " " (List.map atom atoms) ^ "\n"
  ^ String.concat "\n" (List.map (fun c -> ind ^ "  " ^ cond c) conds)

let nf cq_path ra_path =
  let load kind path = Decode.case kind (Sexp.parse (read_file path)) in
  let cq_case = load "cq" cq_path and ra_case = load "ra" ra_path in
  let q = Decode.query (match cq_case.program with
      | [ Sexp.List (Sexp.Atom "query" :: fields) ] -> fields | _ -> raise (Sexp.Error "query")) in
  let p = Decode.plan ra_case.decls (match ra_case.program with
      | [ Sexp.List (Sexp.Atom "plan" :: fields) ] -> fields | _ -> raise (Sexp.Error "plan")) in
  match C.debug_nfs { C.decls = cq_case.decls; query_of = q } p with
  | None -> prerr_endline "certify: outside the fragment"; exit 1
  | Some (n1, n2) ->
      print_endline "== W(q)"; List.iter (fun d -> print_endline (show_disj "" d)) n1;
      print_endline "== p"; List.iter (fun d -> print_endline (show_disj "" d)) n2

(* Surface CQ (FORMAT.md "Surface CQ"): [SurfaceConcrete.normalize_surface],
   then [Concrete.ra_validate]; [SurfaceConcrete.ra_validate_surface_sound].
   Exit status: 0 accepted; 1 rejected; 2 usage or malformed input; 3 the
   surface program is outside the normaliser's fragment (reason on stderr). *)
let load_surface path =
  try Surface.program (Sexp.parse (read_file path)) with
  | Sexp.Error m -> Printf.eprintf "certify: %s: %s\n" path m; exit 2
  | Sys_error m -> Printf.eprintf "certify: %s\n" m; exit 2

let normalize_cmd path =
  match C.normalize_surface (load_surface path) with
  | C.NOk q -> print_endline (Surface.pr_program q)
  | C.NErr m -> Printf.eprintf "certify: out of fragment: %s\n" m; exit 3

let validate_surface surface_path ra_path =
  let s = load_surface surface_path in
  let p =
    try
      let ra_case = Decode.case "ra" (Sexp.parse (read_file ra_path)) in
      Decode.plan ra_case.Decode.decls (match ra_case.Decode.program with
          | [ Sexp.List (Sexp.Atom "plan" :: fields) ] -> fields
          | _ -> raise (Sexp.Error "expected (program (plan ...))"))
    with
    | Sexp.Error m -> Printf.eprintf "certify: %s: %s\n" ra_path m; exit 2
    | Sys_error m -> Printf.eprintf "certify: %s\n" m; exit 2
  in
  match C.normalize_any s with
  | C.NErr m -> Printf.eprintf "certify: out of fragment: normalize: %s\n" m; exit 3
  | C.NOk (n, _) -> (
      match C.validate_nform n p with
      | None -> print_endline "accepted"
      | Some reason -> Printf.eprintf "certify: rejected: %s\n" reason; exit 1)

let () =
  match Sys.argv with
  | [| _; "nf"; cq; ra |] -> nf cq ra
  | [| _; "eval-cq"; path |] -> run "cq" path
  | [| _; "eval-ra"; path |] -> run "ra" path
  | [| _; "ra-validate"; cq; ra |] -> validate cq ra
  | [| _; "ra-validate-surface"; surface; ra |] -> validate_surface surface ra
  | [| _; "normalize"; surface |] -> normalize_cmd surface
  | [| _; "ra-validate-text"; cq; ra |] -> validate_text cq ra
  | [| _; "ra-validate-tokens"; cq; ra |] -> validate_tokens cq ra
  | [| _; "ra-text-check"; ra_tokens; ra |] -> ra_text_check ra_tokens ra
  | [| _; "physical-validate-tokens"; cq; ra; ix; ph |] -> validate_physical_tokens cq ra ix ph
  | [| _; "sequence-validate-tokens"; cq; ra; ix; ph; gr |] -> validate_sequence_tokens cq ra ix ph gr
  | [| _; "read-text"; ("cq" | "ra" | "ix" | "physical" as kind); path |] -> read_text kind path
  | _ ->
      prerr_endline
        "usage: certify (eval-cq | eval-ra) FILE | certify ra-validate CQ_FILE RA_FILE\n\
        \       certify ra-validate-tokens CQ_TOKENS RA_TOKENS | certify ra-validate-text CQ_FILE RA_TOKENS\n\
        \       certify physical-validate-tokens CQ_TOKENS RA_TOKENS IX_TOKENS PHYSICAL_TOKENS\n\
        \       certify sequence-validate-tokens CQ_TOKENS RA_TOKENS IX_TOKENS PHYSICAL_TOKENS GRADE_TOKENS\n\
        \       certify ra-text-check RA_TOKENS RA_FILE | certify read-text (cq | ra | ix | physical) TOKENS";
      exit 2
