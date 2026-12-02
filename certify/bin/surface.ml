(* Surface CQ (certify/FORMAT.md, "Surface CQ"): S-expression reader for
   [Surface.sprogram], and a printer of CQ_NF programs in the (cq ...) syntax.
   Untrusted plumbing, like Sexp and Decode. *)

module C = Certified
open Sexp
open Decode

let sterm (e : Sexp.t) : (C.value, C.payload) C.sterm =
  match e with
  | List [ Atom "name"; x ] -> C.SName (name x)
  | List [ Atom "lit"; v ] -> C.SLit (value v)
  | List [ Atom "expr"; x ] -> C.SExpr (scalar x)
  | _ -> fail "expected a surface term, got %s" (to_string e)

let rec spred (e : Sexp.t) : (C.value, C.payload) C.spred =
  match e with
  | List [ Atom "cmp"; Atom op; a; b ] -> (
      match comparison op with
      | Some c -> C.SCmp (sterm a, c, sterm b)
      | None -> fail "bad comparison %s" op)
  | List (Atom "in" :: t :: ts) -> C.SIn (sterm t, List.map sterm ts)
  | List [ Atom "range"; t; lo; hi ] -> C.SRange (sterm t, sterm lo, sterm hi, false)
  | List [ Atom "range="; t; lo; hi ] -> C.SRange (sterm t, sterm lo, sterm hi, true)
  | List [ Atom "and"; p; q ] -> C.SAnd (spred p, spred q)
  | List [ Atom "or"; p; q ] -> C.SOr (spred p, spred q)
  | _ -> fail "expected a surface predicate, got %s" (to_string e)

let sarg (e : Sexp.t) : (C.value, C.payload) C.sarg =
  match e with
  | Atom "_" -> C.SAWild
  | List [ Atom "name"; x ] -> C.SAName (name x)
  | List [ Atom "lit"; v ] -> C.SALit (value v)
  | List [ Atom "expr"; x ] -> C.SAExpr (scalar x)
  | _ -> fail "expected a surface argument, got %s" (to_string e)

let binder (e : Sexp.t) : string option = match e with Atom "_" -> None | _ -> Some (name e)

let rec sitem (e : Sexp.t) : (C.value, C.payload) C.sitem =
  match e with
  | List (Atom "atom" :: r :: args) -> C.SAtom (name r, List.map sarg args)
  | List (Atom "not" :: r :: args) -> C.SNeg (name r, List.map sarg args)
  | List [ Atom "where"; p ] -> C.SWhere (spred p)
  | List [ Atom "if"; a ] -> C.SIf (scalar a)
  | List [ Atom "let"; x; a ] -> C.SLet (binder x, scalar a)
  | List [ Atom "for"; x; g ] -> C.SFor (binder x, iter g)
  | List (Atom "union" :: bs) -> C.SBlock (C.Union, List.map (fun b -> List.map sitem (list b)) bs)
  | List (Atom "fallback" :: bs) -> C.SBlock (C.Fallback, List.map (fun b -> List.map sitem (list b)) bs)
  | _ -> fail "expected a surface body item, got %s" (to_string e)

let shead (e : Sexp.t) : C.payload C.shead_arg =
  match e with
  | List [ Atom "name"; x ] -> C.SHName (name x)
  | List [ Atom "expr"; x ] -> C.SHExpr (scalar x)
  | _ -> fail "expected a surface head argument, got %s" (to_string e)

let program (doc : Sexp.t list) : (C.value, C.payload) C.sprogram =
  match doc with
  | [ List (Atom "surface" :: fields) ] -> (
      let decls =
        List.map
          (fun d -> match d with
             | List (r :: cols) -> (name r, List.map name cols)
             | _ -> fail "bad declaration %s" (to_string d))
          (field "decls" fields)
      in
      match field "program" fields with
      | [ List (Atom "squery" :: q) ] ->
          let rel = match field "rel" q with [ r ] -> name r | _ -> fail "bad (rel R)" in
          {
            C.sdecls = decls;
            squery_of =
              {
                C.shead_rel = rel;
                shead = List.map shead (field "head" q);
                sbody = List.map sitem (field "body" q);
                scaptures = List.map capture (field "captures" q);
              };
            (* The surface document declares no code domain. *)
            sdoms = [];
          }
      | _ -> fail "expected (program (squery ...))")
  | _ -> fail "expected a single (surface ...) form"

(* ---- printing CQ_NF in the (cq ...) syntax of FORMAT.md ---- *)

let op_string : C.comparison0 -> string = function
  | C.CEq -> "=" | C.CNe -> "!=" | C.CLt -> "<" | C.CLe -> "<=" | C.CGt -> ">" | C.CGe -> ">="

let rexpr_op : C.comparison0 -> string = function C.CEq -> "==" | c -> op_string c

let arith_string : C.arith -> string = function
  | C.Add -> "+" | C.Sub -> "-" | C.Mul -> "*" | C.Div -> "/" | C.Rem -> "%"

let rec pr_rexpr : C.rexpr -> string = function
  | C.RVar x -> Printf.sprintf "(var %s)" x
  | C.RInt z -> Printf.sprintf "(int %s)" (string_of_z z)
  | C.RStr s -> Printf.sprintf "(str %s)" (quote s)
  | C.RChar s -> Printf.sprintf "(char %s)" (quote s)
  | C.RBool b -> Printf.sprintf "(bool %b)" b
  | C.RNeg e -> Printf.sprintf "(neg %s)" (pr_rexpr e)
  | C.RNot e -> Printf.sprintf "(not %s)" (pr_rexpr e)
  | C.RArith (o, a, b) -> Printf.sprintf "(%s %s %s)" (arith_string o) (pr_rexpr a) (pr_rexpr b)
  | C.RCmp (c, a, b) -> Printf.sprintf "(%s %s %s)" (rexpr_op c) (pr_rexpr a) (pr_rexpr b)
  | C.RAnd (a, b) -> Printf.sprintf "(&& %s %s)" (pr_rexpr a) (pr_rexpr b)
  | C.ROr (a, b) -> Printf.sprintf "(|| %s %s)" (pr_rexpr a) (pr_rexpr b)
  | C.RLet (x, a, b) -> Printf.sprintf "(let %s %s %s)" x (pr_rexpr a) (pr_rexpr b)

let rec pr_rgen : C.rgen -> string = function
  | C.GRange (a, b, i) -> Printf.sprintf "(%s %s %s)" (if i then "range=" else "range") (pr_rexpr a) (pr_rexpr b)
  | C.GVec es -> "(vec" ^ String.concat "" (List.map (fun e -> " " ^ pr_rexpr e) es) ^ ")"
  | C.GLet (x, a, g) -> Printf.sprintf "(let %s %s %s)" x (pr_rexpr a) (pr_rgen g)
  | C.GMap (x, g, b) ->
      Printf.sprintf "(map %s %s %s)" (Option.value x ~default:"_") (pr_rgen g) (pr_rexpr b)

let rec pr_payload : C.payload -> string = function
  | C.PScalar e -> pr_rexpr e
  | C.PIter g -> pr_rgen g
  | C.PDomain (_, d, f, e) ->
      Printf.sprintf "(domain %s %s %s)" (quote d)
        (match f with C.DExact -> "exact" | C.DLower -> "lower" | C.DUpper -> "upper")
        (pr_payload e)

let pr_term : (C.value, C.payload) C.term -> string = function
  | C.TVar x -> Printf.sprintf "(var %s)" x
  | C.TLit v -> Printf.sprintf "(lit %s)" (string_of_value v)
  | C.TClosed p -> Printf.sprintf "(closed %s)" (pr_payload p)

let rec pr_cons : (C.value, C.payload) C.constraint0 -> string = function
  | C.Compare (a, c, b) -> Printf.sprintf "(cmp %s %s %s)" (op_string c) (pr_term a) (pr_term b)
  | C.Between (t, a, b) -> Printf.sprintf "(between %s %s %s)" (pr_term t) (pr_term a) (pr_term b)
  | C.Member (t, vs) ->
      Printf.sprintf "(in %s %s)" (pr_term t) (String.concat " " (List.map string_of_value vs))
  | C.Or bs ->
      "(or"
      ^ String.concat "" (List.map (fun b -> " (" ^ String.concat " " (List.map pr_cons b) ^ ")") bs)
      ^ ")"

let rec pr_item : (C.value, C.payload) C.item -> string = function
  | C.Positive (r, args) ->
      "(atom " ^ r
      ^ String.concat ""
          (List.map
             (function
               | C.AVar x -> " (var " ^ x ^ ")"
               | C.ALit v -> " (lit " ^ string_of_value v ^ ")"
               | C.AClosed p -> " (closed " ^ pr_payload p ^ ")")
             args)
      ^ ")"
  | C.Negation (r, args) ->
      "(not " ^ r
      ^ String.concat "" (List.map (function C.NWild -> " _" | C.NTerm t -> " " ^ pr_term t) args)
      ^ ")"
  | C.Identity { C.eq_left = x; eq_right = C.EVar y } -> Printf.sprintf "(identity %s (var %s))" x y
  | C.Identity { C.eq_left = x; eq_right = C.ELit v } ->
      Printf.sprintf "(identity %s (lit %s))" x (string_of_value v)
  | C.Where c -> "(where " ^ pr_cons c ^ ")"
  | C.Filter p -> "(if " ^ pr_payload p ^ ")"
  | C.Let (x, p) -> Printf.sprintf "(let %s %s)" x (pr_payload p)
  | C.For (x, p) -> Printf.sprintf "(for %s %s)" x (pr_payload p)
  | C.Block (k, bs) ->
      "(" ^ (match k with C.Union -> "union" | C.Fallback -> "fallback")
      ^ String.concat "" (List.map (fun b -> " (" ^ String.concat " " (List.map pr_item b) ^ ")") bs)
      ^ ")"

let pr_capture : (C.value, C.payload) C.capture -> string = function
  | C.CapLet (x, p) -> Printf.sprintf "(let %s %s)" x (pr_payload p)
  | C.CapGuard p -> Printf.sprintf "(if %s)" (pr_payload p)

let pr_program (p : (C.value, C.payload) C.program) : string =
  let q = p.C.query_of in
  Printf.sprintf "(query (head %s) (body %s) (captures %s))"
    (String.concat " " q.C.head)
    (String.concat " " (List.map pr_item q.C.body))
    (String.concat " " (List.map pr_capture q.C.captures))
