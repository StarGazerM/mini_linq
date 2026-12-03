(** * Token-text syntax and its reading into the certified fragment

    [Grammar.vy] parses the observer's token text (the [stringify!] of a
    payload at the [cq] or [relational_plan] boundary, [Lexer.v]) into the
    raw syntax below.  The raw syntax keeps exactly the distinctions that the
    Rust encoder [testkit/cq-testkit/src/certify.rs] makes on [syn] trees
    (for example, parentheses are kept, because [cq::rust::variable] does not
    look through them).  [lower_*] then read the raw syntax into the
    certified syntax of [RA.v], [Relational.v] and [RustFragment.v], with the
    encoder's identity readings (certify/FORMAT.md).  Everything else is an
    explicit out-of-fragment error [inr reason].

    This file, [Lexer.v] and [Grammar.vy] are the specification of what token
    text means; they are definitions, not theorems, and so are part of the
    trusted base (certify/README.md). *)

From Stdlib Require Import List String Ascii ZArith Bool.
Import ListNotations.
From MiniLinq Require Import Relational RustFragment Group.
From MiniLinq Require RA CQ Surface IX Physical Sequence.

Local Open Scope string_scope.

(** ** Raw Rust syntax ([syn::Expr] shapes the encoder distinguishes) *)

(** A single-identifier pattern ([x], [mut x]) or [_]. *)
Inductive rpat : Type := PName (x : string) | PWild.

Inductive unop : Type := UNeg | UNot | UDeref.

Inductive binop : Type :=
| BArith (a : arith)
| BCmp (c : comparison)
| BAnd
| BOr.

Inductive rx : Type :=
| XPath (global : bool) (segments : list string)      (** [a::b], [::a::b] *)
| XInt (z : Z)                                         (** integer literal, suffix dropped *)
| XStr (s : string)                                    (** string literal, escapes decoded (UTF-8 bytes) *)
| XChar (s : string)                                   (** character literal, its UTF-8 bytes *)
| XField (receiver : rx) (field : string)              (** [e.f] *)
| XBool (b : bool)
| XParen (e : rx)
| XUnary (op : unop) (e : rx)
| XBinary (op : binop) (l r : rx)
| XCall (f : rx) (args : list rx)
| XMethod (receiver : rx) (method : string) (args : list rx)
| XBlock (lets : list (rpat * rx)) (tail : rx)         (** [{ let p = e; ... tail }] *)
| XRange (lo hi : rx) (inclusive : bool)
| XArray (es : list rx)
| XMacro (global : bool) (path : list string) (args : list rx)  (** [path![e, ...]] *)
| XClosure (params : list rpat) (body : rx)
| XWild                                                (** [_] ([Expr::Infer]) *)
| XIn (t : rx) (es : list rx)                          (** [where] only: [t in [e, ...]] *)
| XInRange (t lo hi : rx) (inclusive : bool).          (** [where] only: [t in lo..hi], [lo..=hi] *)

(** ** Raw RA′ syntax ([cq-lang-ra], [cq_syntax::algebra]) *)

(** A relational term with a raw closed operand: [x], a literal, [@(e)]. *)
Notation rterm := (term value rx).
Notation rconstraint := (constraint value rx).

Inductive rcapture : Type :=
| RCapLet (p : rpat) (reference : bool) (e : rx)   (** [let p = [capture] e] *)
| RCapIf (reference : bool) (e : rx)               (** [if [capture] e] *)
| RCapDomain (k : string) (d : rx) (f : string) (e : rx).
    (** [domain k : T in [id] (d) = f(e)] (cq_syntax [DomainCapture]) *)

(** A declaration as written: each column with its code domain's
    expression, if any. *)
Definition rdecl : Type := (string * list (string * option rx))%type.
Definition rdecl_decl (d : rdecl) : decl := (fst d, map fst (snd d)).
Definition rdecl_doms (d : rdecl) : string * list (option rx) := (fst d, map snd (snd d)).

Inductive rop : Type :=
| OUnit
| ORename (relation : string) (mapping : list (string * string)) (constants : list (string * rterm))
| ONaturalJoin (l r : string)
| OSemijoin (l r : string)
| OProject (input : string) (keep : list string)
| OSelect (input : string) (theta : list rconstraint)
| OGuard (input : string) (reference : bool) (e : rx) (scope : option (list string))
| OBind (input : string) (generator : bool) (p : rpat) (reference : bool) (e : rx)
        (scope : option (list string))
| OUnion (operands : list string) (origin : option RA.origin)
| OAnti (columns : list string) (l r : string)
| OGroup (input : string) (keys : list string) (aggs : list (string * string * list rx)).

Record rplan : Type := RPlan {
  rp_decls : list decl;
  rp_captures : list rcapture;
  rp_defs : list (string * rop);
  rp_output : string;
  rp_head_relation : string;
  rp_head : list rx;
}.

(** ** Raw CQ surface syntax ([cq-lang-cq]: [Program], [Query], [BodyItem])

    A [where] predicate is kept as written: a Rust expression of
    comparisons, [&&], [||] and parentheses, whose leaves may also be the
    relational membership forms [XIn] and [XInRange]. *)
Inductive ritem : Type :=
| IAtom (relation : string) (args : list rx)
| INeg (relation : string) (args : list rx)
| IWhere (p : rx)
| IIf (e : rx)
| ILet (p : rpat) (e : rx)
| IFor (p : rpat) (e : rx)
| IUnion (branches : list (list ritem))
| IFallback (branches : list (list ritem)).

Record rquery : Type := RQuery {
  rq_decls : list decl;
  rq_head_relation : string;
  rq_head : list rx;
  rq_body : list ritem;
  rq_captures : list rcapture;
  rq_doms : list (string * list (option rx));
}.

(** ** Raw IX syntax ([cq-lang-ix] [Program]): the RA′ program and its
    demands, which the grammar builds as [IX.demand] directly. *)
Record rix : Type := RIx {
  ri_plan : rplan;
  ri_demands : list IX.demand;
}.

(** ** Raw Physical syntax ([cq-lang-physical] [Program], [Operator]) *)

Inductive keyed_kind : Type := KProbe | KMerge | KSemi | KAnti.

(** [Keyed]: [[choice] [K] l, r]. *)
Inductive rkeyed : Type :=
| RKeyed (c : option Physical.choice) (columns : list string) (l r : string).

Inductive rpop : Type :=
| PShared (op : rop)                     (** unit, rename, select, guard, bind, project *)
| PRead (how : Physical.read) (input : string) (theta : list rconstraint)  (** [point]/[range] select *)
| PKeyed (kind : keyed_kind) (k : rkeyed)
| PUnion (w : option Physical.witness) (fused : bool) (operands : list string)
         (origin : option RA.origin).

Record rphys : Type := RPhys {
  rh_decls : list decl;
  rh_captures : list rcapture;
  rh_consumer_canonical : bool;
  rh_defs : list (string * (Physical.mode * bool * rpop));
  rh_return_canon : bool;
  rh_return_dedup : bool;
  rh_output : string;
  rh_head_relation : string;
  rh_head : list rx;
}.

(** ** Raw token trees (the Structures and Sequence bodies of the [grade] stack)

    The grammar reads the Structures and Sequence programs as token trees:
    an identifier (every name token, contextual keywords included, by its
    spelling), an integer, a punctuation character, a delimited group, or
    any other token.  [read_sequence] and [read_structures] below read them
    as syn's [Parse] impls do (languages/cq-lang-sequence/src/lib.rs:681-856,
    languages/cq-lang-structures/src/lib.rs:25-45). *)
Inductive rtt : Type :=
| TId (s : string)
| TInt (z : Z)
| TP (p : string)
| TG (delim : string) (ts : list rtt)
| TO.

(** [realization { physical { P } structures { S } sequence { Q } }]
    (facade/cq-stage/src/realization.rs:293-300). *)
Record rgrade : Type := RGrade {
  rg_realization : string;
  rg_physical : rphys;
  rg_structures_kw : string;
  rg_structures : list rtt;
  rg_sequence_kw : string;
  rg_sequence : list rtt;
}.

(** ** Reading the raw syntax *)

(** [inl] a reading, [inr] the out-of-fragment reason. *)
Definition res (A : Type) : Type := (A + string)%type.

Definition rbind {A B} (r : res A) (f : A -> res B) : res B :=
  match r with inl a => f a | inr m => inr m end.

Declare Scope res_scope.
Notation "'do' x <- a ; b" := (rbind a (fun x => b))
  (at level 200, x name, a at level 100, b at level 200) : res_scope.
Local Open Scope res_scope.

Fixpoint map_res {A B} (f : A -> res B) (l : list A) : res (list B) :=
  match l with
  | [] => inl []
  | a :: l' => do b <- f a; do bs <- map_res f l'; inl (b :: bs)
  end.

Fixpoint join (sep : string) (l : list string) : string :=
  match l with
  | [] => ""
  | [x] => x
  | x :: l' => x ++ sep ++ join sep l'
  end.

Definition path_text (global : bool) (segments : list string) : string :=
  (if global then "::" else "") ++ join "::" segments.

(** [i32::MAX] and the other integer bounds (certify.rs [path_constant]). *)
Definition path_constant (global : bool) (segments : list string) : option Z :=
  let t := path_text global segments in
  if String.eqb t "i32::MAX" then Some 2147483647%Z
  else if String.eqb t "i32::MIN" then Some (-2147483648)%Z
  else if String.eqb t "i64::MAX" then Some 9223372036854775807%Z
  else if String.eqb t "i64::MIN" then Some (-9223372036854775808)%Z
  else if String.eqb t "u32::MAX" then Some 4294967295%Z
  else if String.eqb t "u32::MIN" || String.eqb t "usize::MIN" || String.eqb t "u64::MIN" then Some 0%Z
  else if String.eqb t "u64::MAX" || String.eqb t "usize::MAX" then Some 18446744073709551615%Z
  else None.

(** One-argument calls read as the identity (certify.rs [is_identity_call]):
    the path, without one leading [::], is one of these.  [i128::from] and
    [i64::from] are [From] conversions, which Rust defines only where they are
    lossless (widening); values are exact integers ([RustFragment.v]), so a
    widening conversion is the identity. *)
Definition is_identity_call (f : rx) : bool :=
  match f with
  | XPath _ segments =>
      let t := join "::" segments in
      String.eqb t "std::convert::identity" || String.eqb t "core::convert::identity"
      || String.eqb t "std::clone::Clone::clone" || String.eqb t "core::clone::Clone::clone"
      || String.eqb t "Clone::clone"
      || String.eqb t "i128::from" || String.eqb t "i64::from"
  | _ => false
  end.

Definition binder (p : rpat) : string := match p with PName x => x | PWild => "_" end.

Definition kind (e : rx) : string :=
  match e with
  | XPath _ _ => "Expr::Path" | XInt _ | XBool _ | XStr _ | XChar _ => "Expr::Lit" | XParen _ => "Expr::Paren"
  | XField _ _ => "Expr::Field"
  | XUnary _ _ => "Expr::Unary" | XBinary _ _ _ => "Expr::Binary" | XCall _ _ => "Expr::Call"
  | XMethod _ _ _ => "Expr::MethodCall" | XBlock _ _ => "Expr::Block" | XRange _ _ _ => "Expr::Range"
  | XArray _ => "Expr::Array" | XMacro _ _ _ => "Expr::Macro" | XClosure _ _ => "Expr::Closure"
  | XWild => "Expr::Infer"
  | XIn _ _ | XInRange _ _ _ _ => "relational membership"
  end.

(** A Rust expression of the fragment (certify.rs [rexpr]). *)
Fixpoint lower_expr (e : rx) : res rexpr :=
  match e with
  | XParen e' => lower_expr e'
  | XInt z => inl (RInt z)
  | XStr s => inl (RStr s)
  | XChar s => inl (RChar s)
  | XBool b => inl (RBool b)
  | XPath false [x] => inl (RVar x)
  | XPath g segs =>
      match path_constant g segs with
      | Some z => inl (RInt z)
      | None => inr ("Rust path `" ++ path_text g segs ++ "`")
      end
  | XUnary UNeg e' => do a <- lower_expr e'; inl (RNeg a)
  | XUnary UNot e' => do a <- lower_expr e'; inl (RNot a)
  | XUnary UDeref e' => lower_expr e'
  | XBinary op l r =>
      do a <- lower_expr l; do b <- lower_expr r;
      inl (match op with
           | BArith o => RArith o a b
           | BCmp c => RCmp c a b
           | BAnd => RAnd a b
           | BOr => ROr a b
           end)
  | XMethod recv m [] =>
      if String.eqb m "to_owned" || String.eqb m "clone" then lower_expr recv
      (* Premise StoredCoefficient (RustFragment.v): a [Date] / [Decimal<S>]
         value is its stored integer, so these accessors read as the identity. *)
      else if stored_coefficient_method m then lower_expr recv
      else if String.eqb m "unwrap" then
        match recv with
        | XCall (XPath false ["Some"]) [a] => lower_expr a
        | _ => inr "Rust method call `unwrap`"
        end
      else inr ("Rust method call `" ++ m ++ "`")
  | XCall f [a] => if is_identity_call f then lower_expr a else inr "Rust expression kind `Expr::Call`"
  | XBlock lets tail =>
      (fix go (ls : list (rpat * rx)) : res rexpr :=
         match ls with
         | [] => lower_expr tail
         | (p, init) :: ls' => do v <- lower_expr init; do b <- go ls'; inl (RLet (binder p) v b)
         end) lets
  | _ => inr ("Rust expression kind `" ++ kind e ++ "`")
  end.

Definition last_segment (segs : list string) : string := last segs "".

(** A Rust iterable of the fragment (certify.rs [rgen]). *)
Fixpoint lower_gen (e : rx) : res rgen :=
  match e with
  | XParen e' => lower_gen e'
  | XRange lo hi inclusive => do a <- lower_expr lo; do b <- lower_expr hi; inl (GRange a b inclusive)
  | XArray es => do vs <- map_res lower_expr es; inl (GVec vs)
  | XMacro false ["vec"] es => do vs <- map_res lower_expr es; inl (GVec vs)
  | XCall (XPath _ segs) [] =>
      if String.eqb (last_segment segs) "empty" then inl (GVec [])
      else inr "Rust iterable kind `Expr::Call`"
  | XMethod recv m [arg] =>
      if String.eqb m "map" then
        match arg with
        | XClosure [p] body =>
            do g <- lower_gen recv; do b <- lower_expr body;
            inl (GMap (match p with PName x => Some x | PWild => None end) g b)
        | XClosure _ _ => inr "Rust closure arity"
        | _ => inr "Rust map without a closure"
        end
      else inr "Rust iterable kind `Expr::MethodCall`"
  | XBlock lets tail =>
      (fix go (ls : list (rpat * rx)) : res rgen :=
         match ls with
         | [] => lower_gen tail
         | (p, init) :: ls' => do v <- lower_expr init; do g <- go ls'; inl (GLet (binder p) v g)
         end) lets
  | _ => inr ("Rust iterable kind `" ++ kind e ++ "`")
  end.

Definition lower_scalar (e : rx) : res payload := do a <- lower_expr e; inl (PScalar a).
Definition lower_iter (e : rx) : res payload := do g <- lower_gen e; inl (PIter g).

Definition lower_term (t : rterm) : res (term value payload) :=
  match t with
  | TVar x => inl (TVar x)
  | TLit v => inl (TLit v)
  | TClosed e => do p <- lower_scalar e; inl (TClosed p)
  end.

Fixpoint lower_constraint (c : rconstraint) : res (constraint value payload) :=
  match c with
  | Compare l op r => do a <- lower_term l; do b <- lower_term r; inl (Compare a op b)
  | Between t lo hi =>
      do a <- lower_term t; do b <- lower_term lo; do d <- lower_term hi; inl (Between a b d)
  | Member t vs => do a <- lower_term t; inl (Member a vs)
  | Or bs =>
      do bs' <- map_res (fun b => map_res lower_constraint b) bs; inl (Or bs')
  end.

(** The key of a code domain: the text of its expression [D], printed
    canonically (certify.rs [domain_key] prints the same text from the syn
    tree).  Within one program the same text names the same runtime
    domain; the compiler identifies a domain by its interned id, which
    [cq_syntax::intern_domains] assigns by this same spelling
    (languages/cq-syntax/src/lib.rs:250-297). *)
Definition escape (s : string) : string :=
  string_of_list_ascii
    (flat_map (fun c => if Ascii.eqb c "\"%char then ["\"%char; c]
                        else if Ascii.eqb c """"%char then ["\"%char; c]
                        else if Ascii.eqb c "'"%char then ["\"%char; c]
                        else [c]) (list_ascii_of_string s)).

Fixpoint rx_key (e : rx) : option string :=
  let args := fix go (l : list rx) : option (list string) :=
    match l with
    | [] => Some []
    | a :: l' => match rx_key a, go l' with Some x, Some xs => Some (x :: xs) | _, _ => None end
    end in
  match e with
  | XPath g segs => Some (path_text g segs)
  | XStr s => Some ("""" ++ escape s ++ """")
  | XChar s => Some ("'" ++ escape s ++ "'")
  | XBool b => Some (if b then "true" else "false")
  | XParen e' => option_map (fun a => "(" ++ a ++ ")") (rx_key e')
  | XField r f => option_map (fun a => a ++ "." ++ f) (rx_key r)
  | XMethod r m l =>
      match rx_key r, args l with
      | Some a, Some xs => Some (a ++ "." ++ m ++ "(" ++ join "," xs ++ ")")
      | _, _ => None
      end
  | XCall f l =>
      match rx_key f, args l with
      | Some a, Some xs => Some (a ++ "(" ++ join "," xs ++ ")")
      | _, _ => None
      end
  | XUnary UDeref e' => option_map (fun a => "*" ++ a) (rx_key e')
  | _ => None
  end.

Definition domain_key (d : rx) : res string :=
  match rx_key d with
  | Some k => inl k
  | None => inr ("code domain expression of kind `" ++ kind d ++ "`")
  end.

Definition dfun_of (f : string) : res dfun :=
  if String.eqb f "exact" then inl DExact
  else if String.eqb f "lower" then inl DLower
  else if String.eqb f "upper" then inl DUpper
  else inr ("domain function `" ++ f ++ "`").

(** A capture; a domain capture [domain k : T in (D) = f(e)] is the payload
    [PDomain k D f e] (RustFragment.v): its value is the host's code of [e]
    in [D]. *)
Definition lower_capture (c : rcapture) : res (capture value payload) :=
  match c with
  | RCapLet p _ e => do a <- lower_scalar e; inl (CapLet (binder p) a)
  | RCapIf _ e => do a <- lower_scalar e; inl (CapGuard a)
  | RCapDomain k d f e =>
      do key <- domain_key d; do fn <- dfun_of f; do a <- lower_scalar e;
      inl (CapLet k (PDomain k key fn a))
  end.

(** The code domains of the declared columns, by key. *)
Definition lower_doms (ds : list (string * list (option rx))) : res (list (string * list (option string))) :=
  map_res (fun '(R, cols) =>
             do ks <- map_res (fun o => match o with
                                       | Some d => do k <- domain_key d; inl (Some k)
                                       | None => inl None
                                       end) cols;
             inl (R, ks)) ds.

(** [Theta::push_constraint]: a one-branch [or] is its conjuncts; a
    comparison [x = y] or [x = literal] is an equality; anything else a
    constraint. *)
Definition equality_of (c : rconstraint) : option (equality value) :=
  match c with
  | Compare (TVar l) CEq (TVar y) => Some (Equality l (EVar y))
  | Compare (TVar l) CEq (TLit v) => Some (Equality l (ELit v))
  | _ => None
  end.

Fixpoint push (c : rconstraint) (acc : list (equality value) * list rconstraint)
  : list (equality value) * list rconstraint :=
  match c with
  | Or [b] =>
      (fix go (b : list rconstraint) acc :=
         match b with [] => acc | c' :: b' => go b' (push c' acc) end) b acc
  | _ =>
      match equality_of c with
      | Some e => (app (fst acc) [e], snd acc)
      | None => (fst acc, app (snd acc) [c])
      end
  end.

Definition theta (cs : list rconstraint) : list (equality value) * list rconstraint :=
  fold_left (fun acc c => push c acc) cs ([], []).

(** An aggregate name: [count], [sum], [min], [max] ([AggregateKind::parse],
    algebra.rs:75-93; [group::aggregate], cq-lang-cq/src/group.rs:128-136). *)
Definition agg_kind_of (f : string) : option agg_kind :=
  if String.eqb f "count" then Some ACount
  else if String.eqb f "sum" then Some ASum
  else if String.eqb f "min" then Some AMin
  else if String.eqb f "max" then Some AMax
  else None.

(** An aggregate binding of RA′ [group]: [count()], or another fold of one
    normalized variable ([Group::check], algebra.rs:153-177). *)
Definition lower_agg (a : string * string * list rx) : res aggregate :=
  let '(n, f, args) := a in
  match agg_kind_of f with
  | None => inr ("aggregate `" ++ f ++ "`")
  | Some ACount => match args with [] => inl (n, ACount, None) | _ => inr "count() takes no argument" end
  | Some k =>
      match args with
      | [XPath false [x]] => inl (n, k, Some x)
      | _ => inr "aggregate argument is not one variable"
      end
  end.

Definition lower_op (op : rop) : res (RA.operator value payload) :=
  match op with
  | OUnit => inl RA.Unit
  | ORename R m cs =>
      do cs' <- map_res (fun '(col, t) =>
                  match t with
                  | TVar _ => inr "occurrence constant naming a variable"
                  | _ => do t' <- lower_term t; inl (col, t')
                  end) cs;
      inl (RA.Rename R m cs')
  | ONaturalJoin l r => inl (RA.NaturalJoin l r)
  | OSemijoin l r => inl (RA.Semijoin l r)
  | OProject r keep => inl (RA.Project r keep)
  | OSelect r cs =>
      let '(eqs, rest) := theta cs in
      do rest' <- map_res lower_constraint rest; inl (RA.Select r eqs rest')
  | OGuard r _ e s => do a <- lower_scalar e; inl (RA.Guard r a s)
  | OBind r false p _ e s => do a <- lower_scalar e; inl (RA.Bind r false (binder p) a s)
  | OBind r true p _ e s => do g <- lower_iter e; inl (RA.Bind r true (binder p) g s)
  | OUnion rs o => inl (RA.Union rs o)
  | OAnti cols l r => inl (RA.Anti cols l r)
  | OGroup r keys aggs => do a <- map_res lower_agg aggs; inl (RA.Group r keys a)
  end.

(** A bare variable argument ([cq::rust::variable]: a path of one segment,
    no leading [::], not parenthesised). *)
Definition variable (e : rx) : option string :=
  match e with XPath false [x] => Some x | _ => None end.

(** The RA′ plan.  Its declarations are the plan's input relations: every
    declaration except the output head's relation (certify.rs [ra_document]). *)
Definition lower_plan (p : rplan) : res (RA.plan value payload) :=
  do defs <- map_res (fun '(n, op) => do o <- lower_op op; inl (n, o)) (rp_defs p);
  do head <- map_res (fun a => match variable a with
                              | Some x => inl x
                              | None => inr "non-variable output argument"
                              end) (rp_head p);
  do caps <- map_res lower_capture (rp_captures p);
  inl (RA.Plan (filter (fun d => negb (String.eqb (fst d) (rp_head_relation p))) (rp_decls p))
               caps defs (rp_output p) head).

(** ** Reading IX and Physical *)

(** The IX program: its RA′ program read as [lower_plan] reads one, and its
    demands as written. *)
Definition lower_ix (x : rix) : res (IX.program value payload) :=
  do p <- lower_plan (ri_plan x); inl (IX.Program p (ri_demands x)).

Definition lower_pop (op : rpop) : res (Physical.operator value payload) :=
  match op with
  | PShared o =>
      do a <- lower_op o;
      match a with
      | RA.Unit => inl Physical.PUnit
      | RA.Rename R m C => inl (Physical.PRename R m C)
      | RA.Select r eqs cs => inl (Physical.PSelect Physical.Scan r eqs cs)
      | RA.Guard r e s => inl (Physical.PGuard r e s)
      | RA.Bind r g x e s => inl (Physical.PBind r g x e s)
      | RA.Project r keep => inl (Physical.PProject r keep)
      | RA.Group r keys aggs => inl (Physical.PGroup r keys aggs)
      | _ => inr "not a Physical operator"
      end
  | PRead how r cs =>
      let '(eqs, rest) := theta cs in
      do rest' <- map_res lower_constraint rest; inl (Physical.PSelect how r eqs rest')
  | PKeyed KProbe (RKeyed c k l r) => inl (Physical.PProbe c k l r)
  | PKeyed KMerge (RKeyed c k l r) => inl (Physical.PMerge c k l r)
  | PKeyed KSemi (RKeyed c k l r) => inl (Physical.PSemi c k l r)
  | PKeyed KAnti (RKeyed c k l r) => inl (Physical.PAnti c k l r)
  | PUnion w f rs o => inl (Physical.PUnion w f rs o)
  end.

(** The Physical program.  As for RA′, its declarations are all but the
    output head's, and its head arguments are variables. *)
Definition lower_physical (p : rphys) : res (Physical.program value payload) :=
  do defs <- map_res (fun '(n, (m, c, op)) => do o <- lower_pop op; inl (Physical.Definition_ n m c o))
               (rh_defs p);
  do head <- map_res (fun a => match variable a with
                              | Some x => inl x
                              | None => inr "non-variable output argument"
                              end) (rh_head p);
  do caps <- map_res lower_capture (rh_captures p);
  inl (Physical.Program (filter (fun d => negb (String.eqb (fst d) (rh_head_relation p))) (rh_decls p))
                        caps (rh_consumer_canonical p) defs (rh_return_canon p) (rh_return_dedup p)
                        (rh_output p) head).

(** ** Reading the CQ surface ([Surface.v]) *)

(** [cq_syntax::equality::literal]: a literal, or [-] applied to an
    integer literal. *)
Definition literal (e : rx) : option value :=
  match e with
  | XInt z => Some (VInt z)
  | XBool b => Some (VBool b)
  | XStr s => Some (VStr s)
  | XChar s => Some (VChar s)
  | XUnary UNeg (XInt z) => Some (VInt (Z.opp z))
  | _ => None
  end.

(** An atom or negation argument: a bare name ([cq::rust::variable], not
    looking through parentheses), [_], a literal, or a Rust expression. *)
Definition lower_arg (e : rx) : res (Surface.sarg value payload) :=
  match e with
  | XWild => inl Surface.SAWild
  | _ =>
      match variable e, literal e with
      | Some x, _ => inl (Surface.SAName x)
      | None, Some v => inl (Surface.SALit v)
      | None, None => do a <- lower_scalar e; inl (Surface.SAExpr a)
      end
  end.

Fixpoint unparen (e : rx) : rx := match e with XParen e' => unparen e' | _ => e end.

(** A [where] operand ([cq_syntax::constraint::source_term]: parentheses
    removed, then a bare name, a literal, or a Rust expression). *)
Definition lower_sterm (e : rx) : res (Surface.sterm value payload) :=
  let e := unparen e in
  match variable e, literal e with
  | Some x, _ => inl (Surface.SName x)
  | None, Some v => inl (Surface.SLit v)
  | None, None => do a <- lower_scalar e; inl (Surface.SExpr a)
  end.

(** A [where] predicate ([constraint::predicate]): parentheses, [&&],
    [||], and as leaves one comparison or one membership. *)
Fixpoint lower_where (e : rx) : res (Surface.spred value payload) :=
  match e with
  | XParen e' => lower_where e'
  | XBinary BAnd l r => do a <- lower_where l; do b <- lower_where r; inl (Surface.SAnd a b)
  | XBinary BOr l r => do a <- lower_where l; do b <- lower_where r; inl (Surface.SOr a b)
  | XBinary (BCmp c) l r => do a <- lower_sterm l; do b <- lower_sterm r; inl (Surface.SCmp a c b)
  | XIn t es => do a <- lower_sterm t; do ts <- map_res lower_sterm es; inl (Surface.SIn a ts)
  | XInRange t lo hi inclusive =>
      do a <- lower_sterm t; do b <- lower_sterm lo; do c <- lower_sterm hi;
      inl (Surface.SRange a b c inclusive)
  | _ => inr "expected a relational comparison"
  end.

Definition opt_binder (p : rpat) : option string := match p with PName x => Some x | PWild => None end.

Fixpoint lower_item (i : ritem) : res (Surface.sitem value payload) :=
  match i with
  | IAtom R args => do a <- map_res lower_arg args; inl (Surface.SAtom R a)
  | INeg R args => do a <- map_res lower_arg args; inl (Surface.SNeg R a)
  | IWhere w => do p <- lower_where w; inl (Surface.SWhere p)
  | IIf e => do a <- lower_scalar e; inl (Surface.SIf a)
  | ILet p e => do a <- lower_scalar e; inl (Surface.SLet (opt_binder p) a)
  | IFor p e => do g <- lower_iter e; inl (Surface.SFor (opt_binder p) g)
  | IUnion bs => do bs' <- map_res (fun b => map_res lower_item b) bs; inl (Surface.SBlock CQ.Union bs')
  | IFallback bs =>
      do bs' <- map_res (fun b => map_res lower_item b) bs; inl (Surface.SBlock CQ.Fallback bs')
  end.

Definition lower_plain_head (e : rx) : res (Surface.shead_arg payload) :=
  match variable e with
  | Some x => inl (Surface.SHName x)
  | None => do a <- lower_scalar e; inl (Surface.SHExpr a)
  end.

(** A head argument; an unqualified call of [count], [sum], [min] or [max]
    is an aggregate ([group::aggregate], cq-lang-cq/src/group.rs:116-147):
    [count] takes no argument, the others exactly one. *)
Definition lower_head (e : rx) : res (Surface.shead_arg payload) :=
  match e with
  | XCall (XPath false [f]) args =>
      match agg_kind_of f, args with
      | None, _ => lower_plain_head e
      | Some ACount, [] => inl (Surface.SHAgg ACount None)
      | Some ACount, _ => inr "count takes no argument"
      | Some k, [a] => do b <- lower_plain_head a; inl (Surface.SHAgg k (Some b))
      | Some _, _ => inr "sum/min/max take exactly one argument"
      end
  | _ => lower_plain_head e
  end.

(** Authored captures; a capture reference ([let p = capture c]) and a
    code-domain capture (A-Domain's output, not authored) are out of the
    surface fragment. *)
Definition lower_surface_capture (c : rcapture) : res (capture value payload) :=
  match c with
  | RCapLet _ true _ | RCapIf true _ => inr "capture reference in a capture clause"
  | RCapDomain _ _ _ _ => inr "code-domain capture in a surface program"
  | _ => lower_capture c
  end.

Definition lower_query (q : rquery) : res (Surface.sprogram value payload) :=
  do head <- map_res lower_head (rq_head q);
  do body <- map_res lower_item (rq_body q);
  do caps <- map_res lower_surface_capture (rq_captures q);
  do doms <- lower_doms (rq_doms q);
  inl (Surface.SProgram (rq_decls q) (Surface.SQuery (rq_head_relation q) head body caps) doms).


(** ** Reading the graded Sequence stack *)

(** Top-level items of a token tree list, split at [;]. *)
Fixpoint split_at (p : string) (ts : list rtt) : list (list rtt) :=
  match ts with
  | [] => [[]]
  | TP q :: rest => if String.eqb p q then [] :: split_at p rest
                    else match split_at p rest with c :: cs => (TP q :: c) :: cs | [] => [[TP q]] end
  | t :: rest => match split_at p rest with c :: cs => (t :: c) :: cs | [] => [[t]] end
  end.

Definition ident_list (ts : list rtt) : res (list string) :=
  map_res (fun c => match c with [TId x] => inl x | _ => inr "expected an identifier list" end)
          (match ts with [] => [] | _ => split_at "," ts end).

(** Structures: only the canonical references are read
    ([r canon = rows | host | [K];], [CanonSource]); every other entry
    carries no meaning (ir_structures.tex:736-740). *)
Definition canon_entry (e : list rtt) : option (string * Sequence.canon_ref) :=
  match e with
  | [TId r; TId "canon"; TP "="; TId "rows"] => Some (r, Sequence.CanonRows)
  | [TId r; TId "canon"; TP "="; TId "host"] => Some (r, Sequence.CanonHost)
  | [TId r; TId "canon"; TP "="; TG "[" _] => Some (r, Sequence.CanonKeys)
  | _ => None
  end.

Fixpoint filter_some {A} (l : list (option A)) : list A :=
  match l with [] => [] | Some a :: l' => a :: filter_some l' | None :: l' => filter_some l' end.

Definition read_structures (ts : list rtt) : res Sequence.sfacts :=
  match ts with
  | TId "structures" :: TG "{" body :: _ =>
      let entries := match body with TId "providers" :: TG "{" _ :: rest => rest | _ => body end in
      inl (filter_some (map canon_entry (split_at ";" entries)))
  | _ => inr "expected a Structures program"
  end.

(** A term boundary after an identifier: the identifier is a reference
    (lib.rs:739-747). *)
Definition at_boundary (ts : list rtt) : bool :=
  match ts with [] => true | TP ";" :: _ | TP "," :: _ => true | _ => false end.

Definition nat_of (z : Z) : nat := Z.to_nat z.

(** The [=>] of a [choose] arm: its guard is not meaning (BE-Choose). *)
Fixpoint after_arrow (ts : list rtt) : option (list rtt) :=
  match ts with
  | TP "=" :: TP ">" :: rest => Some rest
  | _ :: rest => after_arrow rest
  | [] => None
  end.

Fixpoint read_term (fuel : nat) (ts : list rtt) : res (Sequence.sterm * list rtt) :=
  match fuel with
  | O => inr "Sequence term too deep"
  | S f =>
      let arms (body : list rtt) : res (list Sequence.sterm) :=
        map_res (fun c => do r <- read_term f c;
                          match r with (t, []) => inl t | _ => inr "unexpected tokens after an arm" end)
                (split_at "," body) in
      match ts with
      | TId x :: rest =>
          if at_boundary rest then inl (Sequence.SRef x, rest) else
          match x, rest with
          | "union", TG "[" body :: rest' => do a <- arms body; inl (Sequence.SUnion a, rest')
          | "rows", TId r :: rest' => inl (Sequence.SRows r, rest')
          | "map", TId r :: rest' => do p <- read_term f rest'; inl (Sequence.SMap r (fst p), snd p)
          | "compact", TId r :: rest' => do p <- read_term f rest'; inl (Sequence.SCompact r (fst p), snd p)
          | "flatten", _ => do p <- read_term f rest; inl (Sequence.SFlatten (fst p), snd p)
          | "partition_k", TG "[" ks :: TG "(" [TInt n] :: rest' =>
              do keys <- ident_list ks; do p <- read_term f rest';
              inl (Sequence.SPartition keys (nat_of n) (fst p), snd p)
          | "tile", TInt n :: TId "items" :: TInt _ :: rest' =>
              do p <- read_term f rest'; inl (Sequence.STile (nat_of n) (fst p), snd p)
          | "tile", TInt n :: rest' => do p <- read_term f rest'; inl (Sequence.STile (nat_of n) (fst p), snd p)
          | "lookup", TId b :: TG "[" ks :: rest' =>
              do keys <- ident_list ks; do p <- read_term f rest'; inl (Sequence.SLookup b keys (fst p), snd p)
          | "fold", TId "count" :: rest' => do p <- read_term f rest'; inl (Sequence.SFold Sequence.MCount (fst p), snd p)
          | "fold", TId "or" :: rest' => do p <- read_term f rest'; inl (Sequence.SFold Sequence.MOr (fst p), snd p)
          | "fold", TId "sum" :: TId c :: rest' => do p <- read_term f rest'; inl (Sequence.SFold (Sequence.MSum c) (fst p), snd p)
          | "group", TId r :: rest' => do p <- read_term f rest'; inl (Sequence.SGroup r (fst p), snd p)
          | "canon", _ => do p <- read_term f rest; inl (Sequence.SCanon (fst p), snd p)
          | "store", TId "capacity" :: TInt _ :: rest' => do p <- read_term f rest'; inl (Sequence.SStore (fst p), snd p)
          | "store", _ => do p <- read_term f rest; inl (Sequence.SStore (fst p), snd p)
          | "choose", TG "[" body :: rest' =>
              do a <- map_res (fun c => match after_arrow c with
                                       | Some t => do r <- read_term f t;
                                                   match r with (t', []) => inl t' | _ => inr "unexpected tokens after a choose arm" end
                                       | None => inr "a choose arm without =>"
                                       end) (split_at "," body);
              inl (Sequence.SChoose a, rest')
          | _, _ => inl (Sequence.SRef x, rest)
          end
      | _ => inr "expected a Sequence term"
      end
  end.

(** The nesting bound of a Sequence term (deeper terms are out of the
    fragment, never accepted). *)
Definition term_fuel : nat := 1000.

Definition read_definition (c : list rtt) : res (string * Sequence.sterm) :=
  match c with
  | TId n :: TP "=" :: rest =>
      do r <- read_term term_fuel rest;
      match r with (t, []) => inl (n, t) | _ => inr ("unexpected tokens after Sequence definition " ++ n) end
  | _ => inr "expected a Sequence definition"
  end.

(** [sequence { d; ..; [output p;] } [graded ..] [evidence ..] [representation ..]]:
    only the definitions are meaning. *)
Definition read_sequence (ts : list rtt) : res Sequence.sprogram :=
  match ts with
  | TId "sequence" :: TG "{" body :: _ =>
      let items := filter (fun c => match c with [] => false | TId "output" :: _ => false | _ => true end)
                          (split_at ";" body) in
      do ds <- map_res read_definition items; inl (Sequence.SProgram ds)
  | _ => inr "expected a Sequence program"
  end.

Definition lower_grade (g : rgrade) : res (Physical.program value payload * Sequence.sfacts * Sequence.sprogram) :=
  if negb (String.eqb (rg_realization g) "realization" && String.eqb (rg_structures_kw g) "structures"
           && String.eqb (rg_sequence_kw g) "sequence")
  then inr "expected a realization { physical .. structures .. sequence .. } stack"
  else
    do e <- lower_physical (rg_physical g);
    do f <- read_structures (rg_structures g);
    do q <- read_sequence (rg_sequence g);
    inl (e, f, q).
