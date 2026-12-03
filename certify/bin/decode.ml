(* Decoding the S-expression format (certify/FORMAT.md) into the extracted
   syntax, and printing values.  Untrusted plumbing, like Sexp. *)

module C = Certified
open Sexp

let fail fmt = Printf.ksprintf (fun m -> raise (Error m)) fmt

(* ---- integers: zarith is used only to read and print decimals ---- *)

let rec pos_of_z (n : Z.t) : C.positive =
  if Z.equal n Z.one then C.XH
  else
    let q = Z.shift_right n 1 in
    if Z.testbit n 0 then C.XI (pos_of_z q) else C.XO (pos_of_z q)

let z_of_string (s : string) : C.z =
  let n = try Z.of_string s with _ -> fail "not an integer: %s" s in
  match Z.sign n with
  | 0 -> C.Z0
  | 1 -> C.Zpos (pos_of_z n)
  | _ -> C.Zneg (pos_of_z (Z.neg n))

let rec z_of_pos : C.positive -> Z.t = function
  | C.XH -> Z.one
  | C.XO p -> Z.shift_left (z_of_pos p) 1
  | C.XI p -> Z.succ (Z.shift_left (z_of_pos p) 1)

let string_of_z : C.z -> string = function
  | C.Z0 -> "0"
  | C.Zpos p -> Z.to_string (z_of_pos p)
  | C.Zneg p -> Z.to_string (Z.neg (z_of_pos p))

let is_int s =
  s <> "" && s <> "-"
  && String.for_all (fun c -> (c >= '0' && c <= '9') || c = '-') s
  && String.index_from_opt s 1 '-' = None

(* ---- values ---- *)

let quoted (e : Sexp.t) : string =
  match e with
  | Atom a -> (match unquote a with Some s -> s | None -> fail "expected a quoted string, got %s" a)
  | _ -> fail "expected a quoted string, got %s" (to_string e)

let rec value : Sexp.t -> C.value = function
  | Atom "true" -> C.VBool true
  | Atom "false" -> C.VBool false
  | Atom "none" -> C.VNone
  | List [ Atom "some"; v ] -> C.VSome (value v)
  | List [ Atom "str"; s ] -> C.VStr (quoted s)
  | List [ Atom "char"; s ] -> C.VChar (quoted s)
  | Atom s when is_int s -> C.VInt (z_of_string s)
  | e -> fail "expected a value, got %s" (to_string e)

(* Option values (a min/max fold, Option<T>) print as `none` / `(some v)`;
   strings and characters as `(str "..")` / `(char "..")`. *)
let rec string_of_value : C.value -> string = function
  | C.VInt z -> string_of_z z
  | C.VBool b -> if b then "true" else "false"
  | C.VNone -> "none"
  | C.VSome v -> "(some " ^ string_of_value v ^ ")"
  | C.VStr s -> "(str " ^ quote s ^ ")"
  | C.VChar s -> "(char " ^ quote s ^ ")"

let name : Sexp.t -> string = function
  | Atom s -> s
  | e -> fail "expected a name, got %s" (to_string e)

let names : Sexp.t -> string list = function
  | List l -> List.map name l
  | e -> fail "expected a name list, got %s" (to_string e)

let list : Sexp.t -> Sexp.t list = function
  | List l -> l
  | e -> fail "expected a list, got %s" (to_string e)

(* ---- Rust fragment ---- *)

let comparison : string -> C.comparison0 option = function
  | "==" | "=" -> Some C.CEq
  | "!=" -> Some C.CNe
  | "<" -> Some C.CLt
  | "<=" -> Some C.CLe
  | ">" -> Some C.CGt
  | ">=" -> Some C.CGe
  | _ -> None

let arith : string -> C.arith option = function
  | "+" -> Some C.Add
  | "-" -> Some C.Sub
  | "*" -> Some C.Mul
  | "/" -> Some C.Div
  | "%" -> Some C.Rem
  | _ -> None

let rec rexpr (e : Sexp.t) : C.rexpr =
  match e with
  | List [ Atom "var"; x ] -> C.RVar (name x)
  | List [ Atom "int"; Atom n ] -> C.RInt (z_of_string n)
  | List [ Atom "str"; s ] -> C.RStr (quoted s)
  | List [ Atom "char"; s ] -> C.RChar (quoted s)
  | List [ Atom "bool"; v ] -> (
      match value v with C.VBool b -> C.RBool b | _ -> fail "bad bool %s" (to_string e))
  | List [ Atom "neg"; a ] -> C.RNeg (rexpr a)
  | List [ Atom "not"; a ] -> C.RNot (rexpr a)
  | List [ Atom "&&"; a; b ] -> C.RAnd (rexpr a, rexpr b)
  | List [ Atom "||"; a; b ] -> C.ROr (rexpr a, rexpr b)
  | List [ Atom "let"; x; a; b ] -> C.RLet (name x, rexpr a, rexpr b)
  | List [ Atom op; a; b ] when op <> "=" && comparison op <> None ->
      C.RCmp (Option.get (comparison op), rexpr a, rexpr b)
  | List [ Atom op; a; b ] when arith op <> None ->
      C.RArith (Option.get (arith op), rexpr a, rexpr b)
  | _ -> fail "expected a Rust expression, got %s" (to_string e)

let rec rgen (e : Sexp.t) : C.rgen =
  match e with
  | List [ Atom "range"; a; b ] -> C.GRange (rexpr a, rexpr b, false)
  | List [ Atom "range="; a; b ] -> C.GRange (rexpr a, rexpr b, true)
  | List (Atom "vec" :: es) -> C.GVec (List.map rexpr es)
  | List [ Atom "let"; x; a; g ] -> C.GLet (name x, rexpr a, rgen g)
  | List [ Atom "map"; x; g; b ] ->
      C.GMap ((match x with Atom "_" -> None | _ -> Some (name x)), rgen g, rexpr b)
  | _ -> fail "expected a Rust iterable, got %s" (to_string e)

let scalar e = C.PScalar (rexpr e)
let iter e = C.PIter (rgen e)

(* ---- shared relational syntax ---- *)

let term (e : Sexp.t) : (C.value, C.payload) C.term =
  match e with
  | List [ Atom "var"; x ] -> C.TVar (name x)
  | List [ Atom "lit"; v ] -> C.TLit (value v)
  | List [ Atom "closed"; x ] -> C.TClosed (scalar x)
  | _ -> fail "expected a term, got %s" (to_string e)

let rec constraint_ (e : Sexp.t) : (C.value, C.payload) C.constraint0 =
  match e with
  | List [ Atom "cmp"; Atom op; a; b ] -> (
      match comparison op with
      | Some c -> C.Compare (term a, c, term b)
      | None -> fail "bad comparison %s" op)
  | List [ Atom "between"; t; lo; hi ] -> C.Between (term t, term lo, term hi)
  | List (Atom "in" :: t :: vs) -> C.Member (term t, List.map value vs)
  | List (Atom "or" :: branches) ->
      C.Or (List.map (fun b -> List.map constraint_ (list b)) branches)
  | _ -> fail "expected a predicate, got %s" (to_string e)

let eq_value (e : Sexp.t) : C.value C.eq_value =
  match e with
  | List [ Atom "var"; y ] -> C.EVar (name y)
  | List [ Atom "lit"; v ] -> C.ELit (value v)
  | _ -> fail "expected (var y) or (lit v), got %s" (to_string e)

let dfun : Sexp.t -> C.dfun = function
  | Atom "exact" -> C.DExact
  | Atom "lower" -> C.DLower
  | Atom "upper" -> C.DUpper
  | e -> fail "expected exact, lower or upper, got %s" (to_string e)

(* (let k (domain "KEY" FN OPERAND)): the A-Domain capture of FORMAT.md. *)
let capture (e : Sexp.t) : (C.value, C.payload) C.capture =
  match e with
  | List [ Atom "let"; x; List [ Atom "domain"; d; f; a ] ] ->
      let k = name x in
      C.CapLet (k, C.PDomain (k, quoted d, dfun f, scalar a))
  | List [ Atom "let"; x; a ] -> C.CapLet (name x, scalar a)
  | List [ Atom "if"; a ] -> C.CapGuard (scalar a)
  | _ -> fail "expected a capture, got %s" (to_string e)

(* ---- CQ normal form ---- *)

let atom_arg (e : Sexp.t) : (C.value, C.payload) C.atom_arg =
  match e with
  | List [ Atom "var"; x ] -> C.AVar (name x)
  | List [ Atom "lit"; v ] -> C.ALit (value v)
  | List [ Atom "closed"; x ] -> C.AClosed (scalar x)
  | _ -> fail "expected an atom argument, got %s" (to_string e)

let neg_arg (e : Sexp.t) : (C.value, C.payload) C.neg_arg =
  match e with Atom "_" -> C.NWild | _ -> C.NTerm (term e)

let rec item (e : Sexp.t) : (C.value, C.payload) C.item =
  match e with
  | List (Atom "atom" :: r :: args) -> C.Positive (name r, List.map atom_arg args)
  | List (Atom "not" :: r :: args) -> C.Negation (name r, List.map neg_arg args)
  | List [ Atom "identity"; x; v ] -> C.Identity { C.eq_left = name x; eq_right = eq_value v }
  | List [ Atom "where"; p ] -> C.Where (constraint_ p)
  | List [ Atom "if"; a ] -> C.Filter (scalar a)
  | List [ Atom "let"; x; a ] -> C.Let (name x, scalar a)
  | List [ Atom "for"; x; g ] -> C.For (name x, iter g)
  | List (Atom "union" :: bs) -> C.Block (C.Union, List.map body bs)
  | List (Atom "fallback" :: bs) -> C.Block (C.Fallback, List.map body bs)
  | _ -> fail "expected a body item, got %s" (to_string e)

and body e = List.map item (list e)

let field (key : string) (fields : Sexp.t list) : Sexp.t list =
  match
    List.find_map (function List (Atom k :: rest) when k = key -> Some rest | _ -> None) fields
  with
  | Some rest -> rest
  | None -> fail "missing (%s ...)" key

let query (fields : Sexp.t list) : (C.value, C.payload) C.query =
  {
    C.head = List.map name (field "head" fields);
    body = List.map item (field "body" fields);
    captures = List.map capture (field "captures" fields);
  }

(* ---- RA prime ---- *)

let scope : Sexp.t -> string list option = function
  | Atom "none" -> None
  | e -> Some (names e)

let opt_name : Sexp.t -> string option = function Atom "none" -> None | e -> Some (name e)

let origin : Sexp.t -> C.origin option = function
  | Atom "none" -> None
  | List [ Atom "block"; List (Atom "free" :: f); List (Atom "interface" :: i);
           List [ Atom "fallback"; fb ]; List [ Atom "over"; o ]; List [ Atom "domain"; d ] ] ->
      Some
        {
          C.o_free = List.map name f;
          o_interface = List.map name i;
          o_fallback = (match fb with Atom "true" -> true | _ -> false);
          o_over = opt_name o;
          o_domain = opt_name d;
        }
  | e -> fail "expected a block origin, got %s" (to_string e)

let agg_kind : Sexp.t -> C.agg_kind = function
  | Atom "count" -> C.ACount
  | Atom "sum" -> C.ASum
  | Atom "min" -> C.AMin
  | Atom "max" -> C.AMax
  | e -> fail "expected count, sum, min or max, got %s" (to_string e)

(* AGG ::= (name KIND) | (name KIND arg) *)
let aggregate : Sexp.t -> C.aggregate = function
  | List [ n; k ] -> ((name n, agg_kind k), None)
  | List [ n; k; a ] -> ((name n, agg_kind k), Some (name a))
  | e -> fail "expected an aggregate binding, got %s" (to_string e)

(* (group (valuation x ...) (keys k ...) (aggs AGG ...)), optional *)
let group_record (fields : Sexp.t list) : (string list * string list * C.aggregate list) option =
  match List.find_map (function List (Atom "group" :: rest) -> Some rest | _ -> None) fields with
  | None -> None
  | Some rest ->
      Some (List.map name (field "valuation" rest), List.map name (field "keys" rest),
            List.map aggregate (field "aggs" rest))

let pair (e : Sexp.t) : Sexp.t * Sexp.t =
  match e with List [ a; b ] -> (a, b) | _ -> fail "expected a pair, got %s" (to_string e)

let operator (e : Sexp.t) : (C.value, C.payload) C.operator =
  match e with
  | List [ Atom "unit" ] -> C.Unit
  | List [ Atom "rename"; r; m; cs ] ->
      C.Rename
        ( name r,
          List.map (fun p -> let a, b = pair p in (name a, name b)) (list m),
          List.map (fun p -> let a, b = pair p in (name a, term b)) (list cs) )
  | List [ Atom "join"; l; r ] -> C.NaturalJoin (name l, name r)
  | List [ Atom "semijoin"; l; r ] -> C.Semijoin (name l, name r)
  | List [ Atom "project"; r; keep ] -> C.Project (name r, names keep)
  | List [ Atom "select"; r; eqs; cs ] ->
      C.Select
        ( name r,
          List.map (fun p -> let x, v = pair p in { C.eq_left = name x; eq_right = eq_value v })
            (list eqs),
          List.map constraint_ (list cs) )
  | List [ Atom "guard"; r; a; s ] -> C.Guard (name r, scalar a, scope s)
  | List [ Atom "bind"; r; x; a; s ] -> C.Bind (name r, false, name x, scalar a, scope s)
  | List [ Atom "bind-for"; r; x; g; s ] -> C.Bind (name r, true, name x, iter g, scope s)
  | List [ Atom "union"; rs; o ] -> C.Union0 (names rs, origin o)
  | List [ Atom "anti"; f; l; r ] -> C.Anti (names f, name l, name r)
  | List [ Atom "group"; r; keys; aggs ] -> C.Group (name r, names keys, List.map aggregate (list aggs))
  | _ -> fail "expected an RA operator, got %s" (to_string e)

let plan (decls : C.decl list) (fields : Sexp.t list) : (C.value, C.payload) C.plan =
  let output = field "output" fields in
  let out, head =
    match output with [ o; h ] -> (name o, names h) | _ -> fail "bad (output r (x ...))"
  in
  {
    C.p_decls = decls;
    p_captures = List.map capture (field "captures" fields);
    p_defs = List.map (fun d -> let n, op = pair d in (name n, operator op)) (field "defs" fields);
    p_output = out;
    p_head = head;
  }

(* ---- a whole case ---- *)

type case = {
  decls : C.decl list;
  params : C.value C.row;
  db : C.value C.database;
  program : Sexp.t list;
}

let case (kind : string) (doc : Sexp.t list) : case =
  match doc with
  | [ List (Atom k :: fields) ] when k = kind ->
      let decls =
        List.map
          (fun d -> match d with
             | List (r :: cols) -> (name r, List.map name cols)
             | _ -> fail "bad declaration %s" (to_string d))
          (field "decls" fields)
      in
      let params = List.map (fun p -> let x, v = pair p in (name x, value v)) (field "params" fields) in
      let db =
        List.map
          (fun r -> match r with
             | List (n :: tuples) -> (name n, List.map (fun t -> List.map value (list t)) tuples)
             | _ -> fail "bad relation instance %s" (to_string r))
          (field "db" fields)
      in
      { decls; params; db; program = field "program" fields }
  | _ -> fail "expected a single (%s ...) form" kind
