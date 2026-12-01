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
   (diagnostic, [Concrete.debug_nfs]; not part of any theorem). *)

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
        let q = Decode.query (match case.program with
            | [ Sexp.List (Sexp.Atom "query" :: fields) ] -> fields
            | _ -> raise (Sexp.Error "expected (program (query ...))")) in
        print_answers (C.cq_answers { C.decls = case.decls; query_of = q } case.db case.params)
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
      let q = Decode.query (match cq_case.program with
          | [ Sexp.List (Sexp.Atom "query" :: fields) ] -> fields
          | _ -> raise (Sexp.Error "expected (program (query ...))")) in
      let p = Decode.plan ra_case.decls (match ra_case.program with
          | [ Sexp.List (Sexp.Atom "plan" :: fields) ] -> fields
          | _ -> raise (Sexp.Error "expected (program (plan ...))")) in
      C.ra_validate { C.decls = cq_case.decls; query_of = q } p
    with Sexp.Error m ->
      Printf.eprintf "certify: malformed input: %s\n" m;
      exit 2
  in
  match verdict with
  | None -> print_endline "accepted"
  | Some reason ->
      Printf.eprintf "certify: rejected: %s\n" reason;
      exit 1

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

let () =
  match Sys.argv with
  | [| _; "nf"; cq; ra |] -> nf cq ra
  | [| _; "eval-cq"; path |] -> run "cq" path
  | [| _; "eval-ra"; path |] -> run "ra" path
  | [| _; "ra-validate"; cq; ra |] -> validate cq ra
  | _ ->
      prerr_endline "usage: certify (eval-cq | eval-ra) FILE | certify ra-validate CQ_FILE RA_FILE";
      exit 2
