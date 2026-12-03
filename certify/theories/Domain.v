(** * Code domains: logical values, stored codes and the A-Domain translation

    A database never stores the raw type as it is.  A column declared
    [c : T in [id] (D)] stores the codes of its values in the code domain [D]
    (ir_cq.tex:29-32; [cq_storage::CodeDomain], runtime/cq-storage/src/lib.rs:196-221).
    The *query* denotes over logical values: a surface CQ is read over the
    logical database [L], where such a column holds strings (or whatever its
    values are), and its literals are logical values.  The compiled plan runs
    over the stored database [S], where the column holds codes, and compares
    codes.  The answers it returns hold the codes of the logical answers.

    ** The codec, an explicit trusted parameter

    A [codec] gives, for each domain key [d] (the domain expression [D], read
    as text), the values present in the domain ([c_present]) and the three
    host-once translation functions of [cq_storage::domain] ([c_code d f],
    [f] one of [exact], [lower], [upper]; [None] where the call panics or is
    ill-typed).  Its laws ([codec_laws]) are what the compiled code relies on;
    no Rocq term establishes them for a real dictionary, so they are trusted
    hypotheses of every theorem below (certify/README.md, "Code domains"):

    - [exact_law] (cq-storage lib.rs:199-203, 207-211: "[exact] maps an
      absent value to a code no stored value has"): for a present [x] and
      any [v], [exact x = exact v <-> x = v].  With [v] present this is the
      injectivity of [exact] on the domain, i.e. a decoding with
      [decode (exact x) = x] exists; with [v] absent it says that [v]'s code
      is no present value's code.
    - [lower_law], [upper_law] (lib.rs:203-205, 213-221; [OrderedCodeDomain]):
      for a present [x] and any [v], [x < v <-> exact x < lower v] and
      [x <= v <-> exact x < upper v], the code order being the codes'
      representation order.  A domain without [lower]/[upper]
      ([c_code d DLower v = None]) satisfies them vacuously.

    Dictionary membership ([c_present]) enters through the storage premise
    [stored]: every stored code at a domain column is [exact x] of a present
    logical value [x].

    ** What A-Domain does and which law each step uses

    [adom] realises [cq::domain::translate] (languages/cq-lang-cq/src/domain.rs:137-446)
    on the normal form that [Normalize.normalize] produces (normal.rs:169-174
    runs it at the same point).  It is the one step that moves from logical
    values to codes; [adom_sound] proves it under [codec_laws]:

    | Step (domain.rs) | Rewriting | Law used |
    |---|---|---|
    | positive-atom literal at a domain column, A-DomainLiteral (:343-351) | the literal becomes the closed reference [@(k)] of [k = exact(lit)], once per domain and literal (RL-Occurrence, passes.tex:897-899) | [exact_law] |
    | join of two occurrences of a variable, [x = y] identities, [==]/[!=] between two variables of one domain (:87-91, :224-233, :419-422) | unchanged: codes compared | [exact_law] (injectivity on present values) |
    | [x == t], [x != t] with closed or literal [t] (:261-266) | [x == @(exact t)] | [exact_law] |
    | [x < t], [x >= t] (:49) | [x < @(lower t)], [x >= @(lower t)] | [lower_law] |
    | [x <= t], [x > t] (:50-51) | [x < @(upper t)], [x >= @(upper t)] | [upper_law] |
    | [x between a and b] (:268-284) | [x >= @(lower a)], [x < @(upper b)] | both order laws |
    | [x in [t, ..]] (:285-304) | a disjunction of [x == @(exact t)] | [exact_law] |
    | literal identity [x = lit] (:423-436) | [x == @(exact lit)] | [exact_law] |
    | negated-atom closed operand at a domain column (:394-407) | [@(exact t)] | [exact_law] |
    | answers (WF-Domain, :628-644) | head values are codes | [exact_law] (the answer set is the image of the logical one, injectively) |

    Outside this fragment ([NErr]): an ordered comparison ([<], [<=], [>],
    [>=]) between two code-domain variables, which the compiler compiles to a
    code comparison with no [OrderedCodeDomain] requirement (domain.rs:224-233,
    WF-Domain :478-488; certify/README.md finding); a comparison or join
    across two domains or between a coded and an uncoded variable (Rust
    rejects these too); opaque Rust ([if], [let], [for], computed heads)
    reading a code-domain variable, which sees the code, not the value; a
    [let]/[for] binding a code-domain variable; a literal without a Rust
    literal form; and a head variable at a domain column that is not bound on
    every path. *)

From Stdlib Require Import List String Bool Arith Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Normalize NormalizeSound.
From MiniLinq Require CQ NF.

(** ** Codecs and their laws *)

Record codec (V : Type) : Type := Codec {
  c_present : string -> V -> Prop;
  c_code : string -> dfun -> V -> option V;
}.
Arguments Codec {V} c_present c_code.
Arguments c_present {V} _ _ _.
Arguments c_code {V} _ _ _ _.

Section Laws.
Context {V Rust : Type} (H : Host V Rust) (C : codec V).

Definition exact_law : Prop :=
  forall d x v cx cv, c_present C d x -> c_code C d DExact x = Some cx -> c_code C d DExact v = Some cv ->
    (cx = cv <-> x = v).

Definition lower_law : Prop :=
  forall d x v cx l, c_present C d x -> c_code C d DExact x = Some cx -> c_code C d DLower v = Some l ->
    (cmp_den H CLt x v <-> cmp_den H CLt cx l).

Definition upper_law : Prop :=
  forall d x v cx u, c_present C d x -> c_code C d DExact x = Some cx -> c_code C d DUpper v = Some u ->
    (cmp_den H CLe x v <-> cmp_den H CLt cx u).

Definition codec_laws : Prop := exact_law /\ lower_law /\ upper_law.

(** The stored form [b] of a logical value [a] at a column of domain [od]. *)
Definition encv (od : option string) (a b : V) : Prop :=
  match od with
  | None => b = a
  | Some d => c_present C d a /\ c_code C d DExact a = Some b
  end.

(** Tuples, column by column; a missing domain is [None]. *)
Fixpoint enct (ods : list (option string)) (t u : list V) : Prop :=
  match t, u with
  | [], [] => True
  | a :: t', b :: u' => encv (hd None ods) a b /\ enct (tl ods) t' u'
  | _, _ => False
  end.

(** The column domains of each relation. *)
Definition dmap : Type := list (string * list (option string)).

Definition cols_dom (dm : dmap) (R : string) : list (option string) :=
  match assoc dm R with Some ds => ds | None => [] end.

(** The storage premise: each declared relation of [S] holds exactly the
    encoded tuples of the same relation of [L] (every stored tuple decodes,
    every logical tuple is stored). *)
Definition stored (dm : dmap) (decls : list decl) (L S : database V) : Prop :=
  forall R, In R (map fst decls) ->
    exists tsL tsS, assoc L R = Some tsL /\ assoc S R = Some tsS /\
      (forall u, In u tsS -> exists u', In u' tsL /\ enct (cols_dom dm R) u' u) /\
      (forall u', In u' tsL -> exists u, In u tsS /\ enct (cols_dom dm R) u' u).

End Laws.

(** ** The A-Domain translation of a CQ_NF program *)

Definition odom_eqb (a b : option string) : bool :=
  match a, b with Some x, Some y => String.eqb x y | None, None => true | _, _ => false end.

Lemma odom_eqb_eq a b : odom_eqb a b = true <-> a = b.
Proof.
  destruct a, b; simpl; try (split; congruence).
  rewrite String.eqb_eq. split; congruence.
Qed.

Definition translation (c : comparison) : comparison * dfun :=
  match c with
  | CEq | CNe => (c, DExact)
  | CLt | CGe => (c, DLower)
  | CLe => (CLt, DUpper)
  | CGt => (CGe, DUpper)
  end.

Section Translate.
Context {V Rust : Type} (H : Host V Rust) (rvar : string -> Rust).
Context (dv : string -> option string) (cols : string -> list (option string)) (rels N0 : list string).

Notation item := (CQ.item V Rust).
Notation cons := (constraint V Rust).

(** A generated capture: its name, domain, function and operand. *)
Definition dcap : Type := (string * string * dfun * term V Rust)%type.

Record dst : Type := DSt { ds_caps : list dcap; ds_next : nat }.

Definition isdom (x : string) : bool := match dv x with Some _ => true | None => false end.

Definition tdom_free (t : term V Rust) : bool := match t with TVar x => negb (isdom x) | _ => true end.

Definition is_var (t : term V Rust) : bool := match t with TVar _ => true | _ => false end.

Fixpoint cdom_free (c : cons) : bool :=
  match c with
  | Compare l _ r => tdom_free l && tdom_free r
  | Between t lo hi => tdom_free t && tdom_free lo && tdom_free hi
  | Member t _ => tdom_free t
  | Or bs => forallb (forallb cdom_free) bs
  end.

(** [fresh_capture] (normal.rs:774-781): the next [__cq_c_<n>]. *)
Definition new_cap (st : dst) (d : string) (f : dfun) (t : term V Rust) : nres (string * dst) :=
  k <-- cap_name N0 (ds_next st) ;;;
  NOk (k, DSt (ds_caps st ++ [(k, d, f, t)]) (S (ds_next st))).

Definition code_ref (k : string) : term V Rust := TClosed (rvar k).

(** [x in [v, ..]] at a domain column: one [exact] capture per literal. *)
Fixpoint tr_member (st : dst) (d x : string) (lits : list V) : nres (list cons * dst) :=
  match lits with
  | [] => NOk ([], st)
  | v :: lits' =>
      k <-- new_cap st d DExact (TLit v) ;;;
      r <-- tr_member (snd k) d x lits' ;;;
      NOk (Compare (TVar x) CEq (code_ref (fst k)) :: fst r, snd r)
  end.

Fixpoint tr_conj_with (F : dst -> cons -> nres (list cons * dst)) (st : dst) (b : list cons)
  : nres (list cons * dst) :=
  match b with
  | [] => NOk ([], st)
  | c :: b' => r1 <-- F st c ;;; r2 <-- tr_conj_with F (snd r1) b' ;;; NOk (fst r1 ++ fst r2, snd r2)
  end.

Fixpoint tr_disj_with (F : dst -> cons -> nres (list cons * dst)) (st : dst) (bs : list (list cons))
  : nres (list (list cons) * dst) :=
  match bs with
  | [] => NOk ([], st)
  | b :: bs' => rb <-- tr_conj_with F st b ;;; rs <-- tr_disj_with F (snd rb) bs' ;;; NOk (fst rb :: fst rs, snd rs)
  end.

(** [Translation::constraint] (domain.rs:216-318): one constraint becomes a
    conjunction. *)
Fixpoint tr_cons (st : dst) (c : cons) {struct c} : nres (list cons * dst) :=
  match c with
  | Compare (TVar x) op r =>
      match dv x with
      | Some d =>
          if is_var r then
            match r with
            | TVar y =>
                if odom_eqb (dv y) (Some d) && match op with CEq | CNe => true | _ => false end
                then NOk ([c], st)
                else NErr "an ordered or cross-domain comparison of code-domain variables"
            | _ => NErr "unreachable"
            end
          else
            k <-- new_cap st d (snd (translation op)) r ;;;
            NOk ([Compare (TVar x) (fst (translation op)) (code_ref (fst k))], snd k)
      | None =>
          if tdom_free r then NOk ([c], st) else NErr "a comparison between a coded and an uncoded variable"
      end
  | Between (TVar x) lo hi =>
      match dv x with
      | Some d =>
          if negb (is_var lo) && negb (is_var hi) then
            k1 <-- new_cap st d DLower lo ;;;
            k2 <-- new_cap (snd k1) d DUpper hi ;;;
            NOk ([Compare (TVar x) CGe (code_ref (fst k1)); Compare (TVar x) CLt (code_ref (fst k2))], snd k2)
          else NErr "a code-domain range with a variable bound"
      | None => if cdom_free c then NOk ([c], st) else NErr "a range bound is a code-domain variable"
      end
  | Member (TVar x) lits =>
      match dv x with
      | Some d =>
          r <-- tr_member st d x lits ;;;
          NOk (match fst r with
               | [c1] => [c1]
               | cs => [Or (map (fun c => [c]) cs)]
               end, snd r)
      | None => NOk ([c], st)
      end
  | Or bs => r <-- tr_disj_with tr_cons st bs ;;; NOk ([Or (fst r)], snd r)
  | _ => if cdom_free c then NOk ([c], st) else NErr "a code-domain variable is not the left operand"
  end.

(** A-DomainLiteral's capture of [(d, exact, v)], if one is recorded
    ([literal_code], domain.rs:121-135: the first such capture). *)
Fixpoint find_lit (caps : list dcap) (d : string) (v : V) : option string :=
  match caps with
  | [] => None
  | (k, d', f, t) :: caps' =>
      if String.eqb d d' && match f with DExact => true | _ => false end &&
         match t with TLit w => v_eqb H v w | _ => false end
      then Some k else find_lit caps' d v
  end.

Fixpoint tr_atom (st : dst) (args : list (CQ.atom_arg V Rust)) (ds : list (option string))
  : nres (list (CQ.atom_arg V Rust) * dst) :=
  match args with
  | [] => NOk ([], st)
  | a :: args' =>
      r1 <-- match a, hd None ds with
             | CQ.AVar x, od => if odom_eqb (dv x) od then NOk (a, st)
                               else NErr "a variable occupies columns of different code domains"
             | CQ.ALit _, None | CQ.AClosed _, None => NOk (a, st)
             | CQ.ALit v, Some d =>
                 match find_lit (ds_caps st) d v with
                 | Some k => NOk (CQ.AClosed (rvar k), st)
                 | None => k <-- new_cap st d DExact (TLit v) ;;; NOk (CQ.AClosed (rvar (fst k)), snd k)
                 end
             | CQ.AClosed _, Some _ => NErr "a closed atom restriction at a code-domain column"
             end ;;;
      r2 <-- tr_atom (snd r1) args' (tl ds) ;;;
      NOk (fst r1 :: fst r2, snd r2)
  end.

Fixpoint tr_neg (st : dst) (args : list (CQ.neg_arg V Rust)) (ds : list (option string))
  : nres (list (CQ.neg_arg V Rust) * dst) :=
  match args with
  | [] => NOk ([], st)
  | a :: args' =>
      r1 <-- match a, hd None ds with
             | CQ.NWild, _ => NOk (a, st)
             | CQ.NTerm (TVar x), od => if odom_eqb (dv x) od then NOk (a, st)
                                       else NErr "a negated variable occupies a column of another code domain"
             | CQ.NTerm _, None => NOk (a, st)
             | CQ.NTerm t, Some d => k <-- new_cap st d DExact t ;;; NOk (CQ.NTerm (code_ref (fst k)), snd k)
             end ;;;
      r2 <-- tr_neg (snd r1) args' (tl ds) ;;;
      NOk (fst r1 :: fst r2, snd r2)
  end.

(** Opaque Rust that reads no code-domain variable. *)
Definition pure (e : Rust) : bool := forallb (fun y => negb (isdom y)) (rust_fv H e).

Fixpoint tr_body_with (F : dst -> item -> nres (item * dst)) (st : dst) (b : list item) : nres (list item * dst) :=
  match b with
  | [] => NOk ([], st)
  | i :: b' => r1 <-- F st i ;;; r2 <-- tr_body_with F (snd r1) b' ;;; NOk (fst r1 :: fst r2, snd r2)
  end.

Fixpoint tr_branches_with (F : dst -> item -> nres (item * dst)) (st : dst) (bs : list (list item))
  : nres (list (list item) * dst) :=
  match bs with
  | [] => NOk ([], st)
  | b :: bs' => rb <-- tr_body_with F st b ;;; rs <-- tr_branches_with F (snd rb) bs' ;;; NOk (fst rb :: fst rs, snd rs)
  end.

Definition where_of (cs : list cons) : item :=
  match cs with [c] => CQ.Where c | _ => CQ.Where (Or [cs]) end.

(** [Translation::body] (domain.rs:320-445), item by item in written order,
    branches in place. *)
Fixpoint tr_item (st : dst) (i : item) {struct i} : nres (item * dst) :=
  match i with
  | CQ.Positive R args =>
      if mem R rels then r <-- tr_atom st args (cols R) ;;; NOk (CQ.Positive R (fst r), snd r)
      else NErr "an atom of an undeclared relation"
  | CQ.Negation R args =>
      if mem R rels then r <-- tr_neg st args (cols R) ;;; NOk (CQ.Negation R (fst r), snd r)
      else NErr "a negation of an undeclared relation"
  | CQ.Identity (Equality x (EVar y)) =>
      if odom_eqb (dv x) (dv y) then NOk (i, st) else NErr "an identity across code domains"
  | CQ.Identity (Equality x (ELit v)) =>
      match dv x with
      | Some d => k <-- new_cap st d DExact (TLit v) ;;;
                 NOk (CQ.Where (Compare (TVar x) CEq (code_ref (fst k))), snd k)
      | None => NOk (i, st)
      end
  | CQ.Where c => r <-- tr_cons st c ;;; NOk (where_of (fst r), snd r)
  | CQ.Filter e => if pure e then NOk (i, st) else NErr "opaque Rust reads a code-domain variable"
  | CQ.Let x e | CQ.For x e =>
      if negb (isdom x) && pure e then NOk (i, st)
      else NErr "opaque Rust binds or reads a code-domain variable"
  | CQ.Block k bs => r <-- tr_branches_with tr_item st bs ;;; NOk (CQ.Block k (fst r), snd r)
  end.

Definition tr_body (st : dst) (b : list item) : nres (list item * dst) := tr_body_with tr_item st b.

(** ** Names the translation must avoid

    The capture names generated must not be read by any other host operand
    or payload of the program ([avoid_*]), so that adding their bindings
    changes no other value. *)
Definition tavoid (D : list string) (t : term V Rust) : bool :=
  match t with TClosed e => disjointb (rust_fv H e) D | _ => true end.

Fixpoint cavoid (D : list string) (c : cons) : bool :=
  match c with
  | Compare l _ r => tavoid D l && tavoid D r
  | Between t lo hi => tavoid D t && tavoid D lo && tavoid D hi
  | Member t _ => tavoid D t
  | Or bs => forallb (forallb (cavoid D)) bs
  end.

Fixpoint iavoid (D : list string) (i : item) : bool :=
  match i with
  | CQ.Positive _ args =>
      forallb (fun a => match a with CQ.AClosed e => disjointb (rust_fv H e) D | _ => true end) args
  | CQ.Negation _ args => forallb (fun a => match a with CQ.NTerm t => tavoid D t | CQ.NWild => true end) args
  | CQ.Identity _ => true
  | CQ.Where c => cavoid D c
  | CQ.Filter e | CQ.Let _ e | CQ.For _ e => disjointb (rust_fv H e) D
  | CQ.Block _ bs => forallb (forallb (iavoid D)) bs
  end.

End Translate.

(** ** Variable domains and the whole pass *)

Section Pass.
Context {V Rust : Type} (H : Host V Rust) (rvar : string -> Rust)
        (rdom : string -> string -> dfun -> Rust -> Rust) (rlit : V -> option Rust).

(** The domain of each variable at each of its positive occurrences. *)
Fixpoint atom_vdoms (args : list (CQ.atom_arg V Rust)) (ds : list (option string))
  : list (string * option string) :=
  match args with
  | [] => []
  | CQ.AVar x :: args' => (x, hd None ds) :: atom_vdoms args' (tl ds)
  | _ :: args' => atom_vdoms args' (tl ds)
  end.

Fixpoint item_vdoms (cols : string -> list (option string)) (i : CQ.item V Rust) : list (string * option string) :=
  match i with
  | CQ.Positive R args => atom_vdoms args (cols R)
  | CQ.Block _ bs => flat_map (flat_map (item_vdoms cols)) bs
  | _ => []
  end.

Definition var_dom (vd : list (string * option string)) (x : string) : option string :=
  match assoc vd x with Some od => od | None => None end.

(** The Rust payload of a generated capture: the operand as written. *)
Definition operand_payload (t : term V Rust) : nres Rust :=
  match t with
  | TLit v => match rlit v with Some e => NOk e | None => NErr "a literal without a Rust literal form" end
  | TClosed e => NOk e
  | TVar _ => NErr "a variable operand"
  end.

Definition dcap_capture (c : dcap (V:=V) (Rust:=Rust)) : nres (capture V Rust) :=
  let '(k, d, f, t) := c in e <-- operand_payload t ;;; NOk (CapLet k (rdom k d f e)).

Definition dcap_name (c : dcap (V:=V) (Rust:=Rust)) : string := let '(k, _, _, _) := c in k.

Definition dcap_operand (c : dcap (V:=V) (Rust:=Rust)) : term V Rust := let '(_, _, _, t) := c in t.

Definition top_binders (b : list (CQ.item V Rust)) : list string := flat_map CQ.item_binders b.

(** [adom dm N0 m n q]: the A-Domain translation of the normal form [q]
    whose input relations have the column domains [dm].  Capture names are
    drawn from [__cq_c_m] on (the program's names [N0] excluded), and the
    captures are inserted after the first [n] captures of [q] (before the
    head's, normal.rs:169-174, 250-275).  The result: the translated program,
    the domains of its head columns, and the generated captures. *)
Definition adom (dm : dmap) (N0 : list string) (m n : nat) (q : CQ.program V Rust)
  : nres (CQ.program V Rust * list (option string) * list (dcap (V:=V) (Rust:=Rust))) :=
  let cols := cols_dom dm in
  let rels := map fst (CQ.decls q) in
  let body := CQ.body (CQ.query_of q) in
  let dv := var_dom (flat_map (item_vdoms cols) body) in
  r <-- tr_body H rvar dv cols rels N0 (DSt [] m) body ;;;
  let '(body', st) := r in
  let dcs := ds_caps st in
  let D := map dcap_name dcs in
  let hd := CQ.head (CQ.query_of q) in
  let caps := CQ.captures (CQ.query_of q) in
  let post := skipn n caps in
  dcaps <-- nmap dcap_capture dcs ;;;
  _ <-- nguard (nodupb D) "generated capture names repeat" ;;;
  _ <-- nguard (forallb (iavoid H D) body && forallb (fun c => tavoid H D (dcap_operand c)) dcs)
               "the program reads a generated capture name" ;;;
  _ <-- nguard (disjointb hd D && disjointb (flat_map (fun c => rust_fv H (cap_expr c)) post) D &&
                disjointb (flat_map cap_binder post) D) "a head or capture name is a generated capture name" ;;;
  _ <-- nguard (forallb (fun x => negb (isdom dv x) || mem x (top_binders body)) hd)
               "a coded head variable is not bound on every path" ;;;
  NOk (CQ.Program (CQ.decls q) (CQ.Query hd body' (firstn n caps ++ dcaps ++ post)),
       map dv hd, dcs).

End Pass.

(** ** Soundness of A-Domain *)

Section ValueFacts.
Context {V Rust : Type} (H : Host V Rust) (C : codec V).
Hypothesis HC : codec_laws H C.

Lemma encv_fun od a b1 b2 : encv C od a b1 -> encv C od a b2 -> b1 = b2.
Proof. destruct od; simpl; [intros [_ E1] [_ E2]; congruence|congruence]. Qed.

Lemma encv_inj od a1 a2 b : encv C od a1 b -> encv C od a2 b -> a1 = a2.
Proof.
  destruct od as [d|]; simpl; [|congruence]. intros [P1 E1] [P2 E2].
  destruct HC as [Hx _]. apply (Hx d a1 a2 b b P1 E1 E2). reflexivity.
Qed.

Lemma encv_eq od a b a' b' : encv C od a b -> encv C od a' b' -> (b = b' <-> a = a').
Proof.
  intros E E'. split.
  - intros <-. exact (encv_inj _ _ _ _ E E').
  - intros <-. exact (encv_fun _ _ _ _ E E').
Qed.

Lemma enct_fun ods t u1 u2 : enct C ods t u1 -> enct C ods t u2 -> u1 = u2.
Proof.
  revert ods u1 u2. induction t as [|a t IH]; intros ods [|b1 u1] [|b2 u2]; simpl; try tauto.
  intros [E1 T1] [E2 T2]. f_equal; [exact (encv_fun _ _ _ _ E1 E2)|exact (IH _ _ _ T1 T2)].
Qed.

Lemma veq_dec (a v : V) : a = v \/ a <> v.
Proof.
  destruct (v_eqb H a v) eqn:E; [left; apply (v_eqb_spec H); exact E|right; apply (v_eqb_false H); exact E].
Qed.

Lemma ge_not_lt (a v : V) : cmp_den H CGe a v <-> ~ cmp_den H CLt a v.
Proof.
  cbn [cmp_den]. split.
  - intros Hva [Hav Ne]. apply Ne. apply (v_leb_antisym H); auto.
  - intros Hn. destruct (veq_dec a v) as [->|Ne]; [apply (v_leb_refl H)|].
    destruct (v_leb_total H v a) as [E|E]; [exact E|exfalso; apply Hn; auto].
Qed.

Lemma gt_not_le (a v : V) : cmp_den H CGt a v <-> ~ cmp_den H CLe a v.
Proof.
  cbn [cmp_den]. split.
  - intros [Hva Ne] Hav. apply Ne. apply (v_leb_antisym H); auto.
  - intros Hn. destruct (v_leb_total H a v) as [E|E]; [contradiction|]. split; auto.
    intros ->. apply Hn. apply (v_leb_refl H).
Qed.

(** A translated comparison against the captured code ([translation],
    passes.tex:75-82) holds exactly when the logical comparison does. *)
Lemma translation_sound d op a b v c :
  encv C (Some d) a b -> c_code C d (snd (translation op)) v = Some c ->
  (cmp_den H (fst (translation op)) b c <-> cmp_den H op a v).
Proof.
  destruct HC as [Hx [Hl Hu]]. intros [P E] Ec. destruct op; cbn [translation fst snd] in *.
  - exact (Hx d a v b c P E Ec).
  - cbn [cmp_den]. rewrite (Hx d a v b c P E Ec). tauto.
  - symmetry. exact (Hl d a v b c P E Ec).
  - symmetry. exact (Hu d a v b c P E Ec).
  - rewrite ge_not_lt, gt_not_le, (Hu d a v b c P E Ec). tauto.
  - rewrite !ge_not_lt, (Hl d a v b c P E Ec). tauto.
Qed.

End ValueFacts.


(** *** The translation only adds captures *)

Section Ext.
Context {V Rust : Type} (H : Host V Rust) (rvar : string -> Rust).
Context (dv : string -> option string) (cols : string -> list (option string)) (rels N0 : list string).

Definition ext (st st' : dst (V:=V) (Rust:=Rust)) : Prop := exists l, ds_caps st' = ds_caps st ++ l.

Lemma ext_refl (st : dst (V:=V) (Rust:=Rust)) : ext st st.
Proof. exists []. rewrite app_nil_r. reflexivity. Qed.

Lemma ext_trans a b c : ext a b -> ext b c -> ext a c.
Proof. intros [l1 E1] [l2 E2]. exists (l1 ++ l2). rewrite E2, E1, app_assoc. reflexivity. Qed.

Lemma ext_incl a b : ext a b -> incl (ds_caps a) (ds_caps b).
Proof. intros [l E] x Hx. rewrite E. apply in_or_app. auto. Qed.

Lemma new_cap_spec (st : dst (V:=V) (Rust:=Rust)) d f t k st' :
  new_cap N0 st d f t = NOk (k, st') -> ds_caps st' = ds_caps st ++ [(k, d, f, t)].
Proof. unfold new_cap. intros E. nbn E k' Ek. inversion E. reflexivity. Qed.

Lemma new_cap_ext (st : dst (V:=V) (Rust:=Rust)) d f t r : new_cap N0 st d f t = NOk r -> ext st (snd r).
Proof. destruct r as [k st']. intros E. unfold ext. simpl. rewrite (new_cap_spec _ _ _ _ _ _ E). eexists. reflexivity. Qed.

Lemma new_cap_in (st : dst (V:=V) (Rust:=Rust)) d f t r : new_cap N0 st d f t = NOk r -> In (fst r, d, f, t) (ds_caps (snd r)).
Proof. destruct r as [k st']. intros E. simpl. rewrite (new_cap_spec _ _ _ _ _ _ E). apply in_or_app. simpl. auto. Qed.

Lemma tr_member_ext lits : forall st d x r, tr_member rvar N0 st d x lits = NOk r -> ext st (snd r).
Proof.
  induction lits as [|v lits IH]; intros st d x r E; cbn [tr_member] in E.
  - inversion E. apply ext_refl.
  - nbn E k Ek. nbn E r2 E2. inversion E; subst. simpl.
    exact (ext_trans _ _ _ (new_cap_ext _ _ _ _ _ Ek) (IH _ _ _ _ E2)).
Qed.

Lemma tr_conj_ext F b : Forall (fun c => forall st r, F st c = NOk r -> ext st (snd r)) b ->
  forall st r, tr_conj_with F st b = NOk r -> ext st (snd r).
Proof.
  induction b as [|c b IH]; intros Hb st r E; cbn [tr_conj_with] in E.
  - inversion E. apply ext_refl.
  - inversion Hb as [|? ? Hc Hb']; subst.
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. simpl. exact (ext_trans _ _ _ (Hc _ _ E1) (IH Hb' _ _ E2)).
Qed.

Lemma tr_disj_ext F bs : Forall (Forall (fun c => forall st r, F st c = NOk r -> ext st (snd r))) bs ->
  forall st r, tr_disj_with F st bs = NOk r -> ext st (snd r).
Proof.
  induction bs as [|b bs IH]; intros Hbs st r E; cbn [tr_disj_with] in E.
  - inversion E. apply ext_refl.
  - inversion Hbs as [|? ? Hb Hbs']; subst.
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. simpl.
    exact (ext_trans _ _ _ (tr_conj_ext F b Hb _ _ E1) (IH Hbs' _ _ E2)).
Qed.

Lemma tr_cons_ext c : forall st r, tr_cons rvar dv N0 st c = NOk r -> ext st (snd r).
Proof.
  induction c as [l op r0|t lo hi|t lits|bs IH] using constraint_ind'; intros st r E; cbn [tr_cons] in E.
  - destruct l as [x|v|e];
      try (destruct (cdom_free dv _); [inversion E; subst; apply ext_refl|discriminate]).
    destruct (dv x) as [d|].
    + destruct (is_var r0).
      * destruct r0; try discriminate. destruct (_ && _); [inversion E; subst; apply ext_refl|discriminate].
      * nbn E k Ek. inversion E; subst. exact (new_cap_ext _ _ _ _ _ Ek).
    + destruct (tdom_free dv r0); [inversion E; subst; apply ext_refl|discriminate].
  - destruct t as [x|v|e];
      try (destruct (cdom_free dv _); [inversion E; subst; apply ext_refl|discriminate]).
    destruct (dv x) as [d|].
    + destruct (_ && _); [|discriminate]. nbn E k1 E1. nbn E k2 E2. inversion E; subst. simpl.
      exact (ext_trans _ _ _ (new_cap_ext _ _ _ _ _ E1) (new_cap_ext _ _ _ _ _ E2)).
    + destruct (cdom_free dv _); [inversion E; subst; apply ext_refl|discriminate].
  - destruct t as [x|v|e];
      try (destruct (cdom_free dv _); [inversion E; subst; apply ext_refl|discriminate]).
    destruct (dv x) as [d|]; [|inversion E; subst; apply ext_refl].
    nbn E r1 E1. inversion E; subst. simpl. exact (tr_member_ext _ _ _ _ _ E1).
  - nbn E r1 E1. inversion E; subst. simpl. exact (tr_disj_ext _ bs IH _ _ E1).
Qed.

Lemma tr_atom_ext args : forall st ds r, tr_atom H rvar dv N0 st args ds = NOk r -> ext st (snd r).
Proof.
  induction args as [|a args IH]; intros st ds r E; cbn [tr_atom] in E.
  - inversion E. apply ext_refl.
  - nbn E r1 E1. nbn E r2 E2. inversion E; subst. simpl.
    apply (ext_trans _ (snd r1)); [|exact (IH _ _ _ E2)].
    destruct a as [x|v|e]; destruct (hd None ds) as [d|]; simpl in E1;
      try (destruct (odom_eqb _ _); [inversion E1; subst; apply ext_refl|discriminate]);
      try (inversion E1; subst; apply ext_refl); try discriminate.
    destruct (find_lit H (ds_caps st) d v); [inversion E1; subst; apply ext_refl|].
    nbn E1 k Ek. inversion E1; subst. exact (new_cap_ext _ _ _ _ _ Ek).
Qed.

Lemma tr_neg_ext args : forall st ds r, tr_neg rvar dv N0 st args ds = NOk r -> ext st (snd r).
Proof.
  induction args as [|a args IH]; intros st ds r E; cbn [tr_neg] in E.
  - inversion E. apply ext_refl.
  - nbn E r1 E1. nbn E r2 E2. inversion E; subst. simpl.
    apply (ext_trans _ (snd r1)); [|exact (IH _ _ _ E2)].
    destruct a as [[x|v|e]|]; destruct (hd None ds) as [d|]; simpl in E1;
      try (destruct (odom_eqb _ _); [inversion E1; subst; apply ext_refl|discriminate]);
      try (inversion E1; subst; apply ext_refl).
    + nbn E1 k Ek. inversion E1; subst. exact (new_cap_ext _ _ _ _ _ Ek).
    + nbn E1 k Ek. inversion E1; subst. exact (new_cap_ext _ _ _ _ _ Ek).
Qed.

Lemma tr_body_ext F b : Forall (fun i => forall st r, F st i = NOk r -> ext st (snd r)) b ->
  forall st r, tr_body_with F st b = NOk r -> ext st (snd r).
Proof.
  induction b as [|i b IH]; intros Hb st r E; cbn [tr_body_with] in E.
  - inversion E. apply ext_refl.
  - inversion Hb as [|? ? Hi Hb']; subst.
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. simpl. exact (ext_trans _ _ _ (Hi _ _ E1) (IH Hb' _ _ E2)).
Qed.

Lemma tr_branches_ext F bs : Forall (Forall (fun i => forall st r, F st i = NOk r -> ext st (snd r))) bs ->
  forall st r, tr_branches_with F st bs = NOk r -> ext st (snd r).
Proof.
  induction bs as [|b bs IH]; intros Hbs st r E; cbn [tr_branches_with] in E.
  - inversion E. apply ext_refl.
  - inversion Hbs as [|? ? Hb Hbs']; subst.
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. simpl.
    exact (ext_trans _ _ _ (tr_body_ext F b Hb _ _ E1) (IH Hbs' _ _ E2)).
Qed.

Lemma tr_item_ext i : forall st r, tr_item H rvar dv cols rels N0 st i = NOk r -> ext st (snd r).
Proof.
  induction i as [R args|R args|e|c|e|x e|x e|k bs IH] using CQ.item_ind'; intros st r E;
    cbn [tr_item] in E.
  - destruct (mem R rels); [|discriminate]. nbn E r1 E1. inversion E; subst. exact (tr_atom_ext _ _ _ _ E1).
  - destruct (mem R rels); [|discriminate]. nbn E r1 E1. inversion E; subst. exact (tr_neg_ext _ _ _ _ E1).
  - destruct e as [x [y|v]].
    + destruct (odom_eqb _ _); [inversion E; subst; apply ext_refl|discriminate].
    + destruct (dv x) as [d|]; [|inversion E; subst; apply ext_refl].
      nbn E k Ek. inversion E; subst. exact (new_cap_ext _ _ _ _ _ Ek).
  - nbn E r1 E1. inversion E; subst. exact (tr_cons_ext _ _ _ E1).
  - destruct (pure H dv e); [inversion E; subst; apply ext_refl|discriminate].
  - destruct (_ && _); [inversion E; subst; apply ext_refl|discriminate].
  - destruct (_ && _); [inversion E; subst; apply ext_refl|discriminate].
  - nbn E r1 E1. inversion E; subst. exact (tr_branches_ext _ bs IH _ _ E1).
Qed.

Lemma tr_body_item_ext b st r : tr_body_with (tr_item H rvar dv cols rels N0) st b = NOk r -> ext st (snd r).
Proof. apply tr_body_ext. apply Forall_forall. intros i _. apply tr_item_ext. Qed.

End Ext.

(** *** Simulation: the translated program over the stored database *)

Lemma all_P_ext {A} (P Q : A -> Prop) b : Forall (fun c => P c <-> Q c) b -> (all_P P b <-> all_P Q b).
Proof. induction 1 as [|c b Hc _ IH]; simpl; tauto. Qed.

Lemma any_P_ext {A} (P Q : A -> Prop) b : Forall (fun c => P c <-> Q c) b -> (any_P P b <-> any_P Q b).
Proof. induction 1 as [|c b Hc _ IH]; simpl; tauto. Qed.

Lemma any_all_single {A} (P : A -> Prop) cs : any_P (all_P P) (map (fun c => [c]) cs) <-> any_P P cs.
Proof. induction cs as [|c cs IH]; simpl; tauto. Qed.

Section Sim.
Context {V Rust : Type} (H : Host V Rust) (rvar : string -> Rust) (C : codec V).
Context (dv : string -> option string) (cols : string -> list (option string)) (rels N0 : list string).
Context (L S : database V) (h0 h1 : row V) (D : list string) (dcs : list (dcap (V:=V) (Rust:=Rust))).
Hypothesis Hfvp : FreeVariablePreservation H.
Hypothesis Hrvar : forall x s, rust_value H (rvar x) s = s x.
Hypothesis HC : codec_laws H C.
Hypothesis Hst : forall R, In R rels ->
  exists tsL tsS, assoc L R = Some tsL /\ assoc S R = Some tsS /\
    (forall u, In u tsS -> exists u', In u' tsL /\ enct C (cols R) u' u) /\
    (forall u', In u' tsL -> exists u, In u tsS /\ enct C (cols R) u' u).
Hypothesis Hh : forall x, ~ In x D -> lookup h1 x = lookup h0 x.
Hypothesis Hcaps : forall k d f t, In (k, d, f, t) dcs ->
  exists v c, term_value H h0 [] t = Some v /\ c_code C d f v = Some c /\ lookup h1 k = Some c.

(** [rho] (logical) and [sigma] (stored) bind the same names; a variable's
    stored value is its logical value encoded in its domain. *)
Definition encr (rho sigma : row V) : Prop := forall x,
  match lookup rho x, lookup sigma x with
  | Some a, Some b => encv C (dv x) a b
  | None, None => True
  | _, _ => False
  end.

Lemma encr_nil : encr [] [].
Proof. intros x. exact I. Qed.

Lemma encr_none rho sigma x : encr rho sigma -> (lookup rho x = None <-> lookup sigma x = None).
Proof.
  intros E. specialize (E x). destruct (lookup rho x), (lookup sigma x); split; intros; try discriminate;
    try reflexivity; contradiction.
Qed.

Lemma encr_plain rho sigma x : encr rho sigma -> dv x = None -> lookup sigma x = lookup rho x.
Proof.
  intros E N. specialize (E x). rewrite N in E. simpl in E.
  destruct (lookup rho x), (lookup sigma x); try contradiction; congruence.
Qed.

Lemma encr_some rho sigma x a : encr rho sigma -> lookup rho x = Some a ->
  exists b, lookup sigma x = Some b /\ encv C (dv x) a b.
Proof. intros E Ea. specialize (E x). rewrite Ea in E. destruct (lookup sigma x); [eauto|contradiction]. Qed.

Lemma encr_some_r rho sigma x b : encr rho sigma -> lookup sigma x = Some b ->
  exists a, lookup rho x = Some a /\ encv C (dv x) a b.
Proof. intros E Eb. specialize (E x). rewrite Eb in E. destruct (lookup rho x); [eauto|contradiction]. Qed.

Lemma encr_update rho sigma x a b : encr rho sigma -> encv C (dv x) a b ->
  encr (update rho x a) (update sigma x b).
Proof.
  intros E Ev y. rewrite !NF.lookup_update. destruct (String.eqb y x) eqn:Ey; [|apply E].
  apply String.eqb_eq in Ey. subst. exact Ev.
Qed.

Lemma encr_restrict rho sigma k1 k2 : encr rho sigma -> (forall x, mem x k1 = mem x k2) ->
  encr (restrict rho k1) (restrict sigma k2).
Proof. intros E K x. rewrite !NF.lookup_restrict, K. destruct (mem x k2); [apply E|exact I]. Qed.

Lemma mem_dom_encr rho sigma x : encr rho sigma -> mem x (dom rho) = mem x (dom sigma).
Proof.
  intros E. destruct (mem x (dom rho)) eqn:E1, (mem x (dom sigma)) eqn:E2; auto.
  - apply mem_In, NF.lookup_in_dom in E1. apply mem_false in E2. exfalso. apply E2.
    apply NF.lookup_in_dom. intros N. apply E1. apply (encr_none _ _ _ E). exact N.
  - apply mem_In, NF.lookup_in_dom in E2. apply mem_false in E1. exfalso. apply E1.
    apply NF.lookup_in_dom. intros N. apply E2. apply (encr_none _ _ _ E). exact N.
Qed.

Lemma host_same e : disjointb (rust_fv H e) D = true -> rust_value H e (lookup h1) = rust_value H e (lookup h0).
Proof.
  intros Hd. assert (A : agree_on (rust_fv H e) (lookup h1) (lookup h0)).
  { intros x Hx. apply Hh. exact (proj1 (disjointb_spec _ _) Hd x Hx). }
  exact (proj1 (Hfvp e _ _ A)).
Qed.

Lemma env_same e rho sigma : encr rho sigma -> pure H dv e = true -> disjointb (rust_fv H e) D = true ->
  rust_value H e (env h1 sigma) = rust_value H e (env h0 rho) /\
  rust_test H e (env h1 sigma) = rust_test H e (env h0 rho) /\
  rust_iter H e (env h1 sigma) = rust_iter H e (env h0 rho).
Proof.
  intros E Hp Hd. apply Hfvp. intros x Hx. unfold env.
  assert (Nx : dv x = None).
  { unfold pure in Hp. rewrite forallb_forall in Hp. specialize (Hp x Hx). unfold isdom in Hp.
    destruct (dv x); [discriminate|reflexivity]. }
  rewrite (encr_plain _ _ _ E Nx). destruct (lookup rho x); [reflexivity|]. apply Hh.
  exact (proj1 (disjointb_spec _ _) Hd x Hx).
Qed.

Lemma closed_value h (rho : row V) (t : term V Rust) : is_var t = false -> term_value H h rho t = term_value H h [] t.
Proof. destruct t; simpl; intros E; [discriminate|reflexivity|reflexivity]. Qed.

Lemma code_value (st : dst (V:=V) (Rust:=Rust)) k d f t : incl (ds_caps st) dcs -> In (k, d, f, t) (ds_caps st) ->
  exists v c, term_value H h0 [] t = Some v /\ c_code C d f v = Some c /\
              rust_value H (rvar k) (lookup h1) = Some c.
Proof. intros I Hin. destruct (Hcaps k d f t (I _ Hin)) as [v [c [E1 [E2 E3]]]]. exists v, c. rewrite Hrvar. auto. Qed.

Lemma term_same (rho sigma : row V) t : encr rho sigma -> tdom_free dv t = true -> tavoid H D t = true ->
  term_value H h1 sigma t = term_value H h0 rho t.
Proof.
  intros E Hf Ha. destruct t as [x|v|e]; simpl in *.
  - apply encr_plain; auto. unfold isdom in Hf. destruct (dv x); [discriminate|reflexivity].
  - reflexivity.
  - apply host_same. exact Ha.
Qed.

Lemma cons_same (rho sigma : row V) c : encr rho sigma -> cdom_free dv c = true -> cavoid H D c = true ->
  (constraint_den H h1 sigma c <-> constraint_den H h0 rho c).
Proof.
  intros E. induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'; intros Hf Ha;
    cbn [cdom_free cavoid] in Hf, Ha; rewrite ?andb_true_iff in Hf, Ha.
  - destruct Hf as [Hl Hr]. destruct Ha as [Al Ar]. cbn [constraint_den].
    rewrite (term_same _ _ l E Hl Al), (term_same _ _ r E Hr Ar). tauto.
  - destruct Hf as [[Ht Hlo] Hhi]. destruct Ha as [[At Alo] Ahi]. cbn [constraint_den].
    rewrite (term_same _ _ t E Ht At), (term_same _ _ lo E Hlo Alo), (term_same _ _ hi E Hhi Ahi). tauto.
  - cbn [constraint_den]. rewrite (term_same _ _ t E Hf Ha). tauto.
  - cbn [constraint_den]. apply any_P_ext. rewrite Forall_forall in IH |- *. intros b Hb.
    apply all_P_ext. specialize (IH b Hb). rewrite Forall_forall in IH |- *. intros c Hc.
    rewrite forallb_forall in Hf, Ha. specialize (Hf b Hb). specialize (Ha b Hb).
    rewrite forallb_forall in Hf, Ha. exact (IH c Hc (Hf c Hc) (Ha c Hc)).
Qed.

Lemma varvar (rho sigma : row V) x y op : encr rho sigma -> dv x = dv y -> (op = CEq \/ op = CNe) ->
  (constraint_den H h1 sigma (Compare (TVar x) op (TVar y)) <-> constraint_den H h0 rho (Compare (TVar x) op (TVar y))).
Proof.
  intros E Dxy Op. cbn [constraint_den term_value].
  assert (K : forall a b a' b', encv C (dv x) a a' -> encv C (dv y) b b' -> (cmp_den H op a' b' <-> cmp_den H op a b)).
  { intros a b a' b' Ea Eb. rewrite <- Dxy in Eb. pose proof (encv_eq H C HC _ _ _ _ _ Ea Eb) as Q.
    destruct Op as [->| ->]; cbn [cmp_den]; tauto. }
  split.
  - intros [a' [b' [Ea [Eb Hc]]]].
    destruct (encr_some_r _ _ _ _ E Ea) as [a [Ea0 Va]]. destruct (encr_some_r _ _ _ _ E Eb) as [b [Eb0 Vb]].
    exists a, b. split; [exact Ea0|split; [exact Eb0|]]. apply (K a b a' b' Va Vb). exact Hc.
  - intros [a [b [Ea [Eb Hc]]]].
    destruct (encr_some _ _ _ _ E Ea) as [a' [Ea0 Va]]. destruct (encr_some _ _ _ _ E Eb) as [b' [Eb0 Vb]].
    exists a', b'. split; [exact Ea0|split; [exact Eb0|]]. apply (K a b a' b' Va Vb). exact Hc.
Qed.

(** A translated comparison [x op' @(k)] against the code of [t]. *)
Lemma code_cmp (rho sigma : row V) x d op t (st : dst (V:=V) (Rust:=Rust)) k :
  encr rho sigma -> dv x = Some d -> is_var t = false -> incl (ds_caps st) dcs ->
  In (k, d, snd (translation op), t) (ds_caps st) ->
  (constraint_den H h1 sigma (Compare (TVar x) (fst (translation op)) (code_ref rvar k)) <->
   constraint_den H h0 rho (Compare (TVar x) op t)).
Proof.
  intros E Dx Nv I Hin. destruct (code_value st k d _ t I Hin) as [v [c [Et [Ec Ek]]]].
  cbn [constraint_den term_value code_ref]. rewrite Ek, (closed_value h0 rho t Nv), Et. split.
  - intros [b [c' [Eb [Ec' Hc]]]]. inversion Ec'; subst c'.
    destruct (encr_some_r _ _ _ _ E Eb) as [a [Ea Va]]. rewrite Dx in Va.
    exists a, v. split; [exact Ea|split; [reflexivity|]]. apply (translation_sound H C HC d op a b v c Va Ec). exact Hc.
  - intros [a [v' [Ea [Ev' Hc]]]]. inversion Ev'; subst v'.
    destruct (encr_some _ _ _ _ E Ea) as [b [Eb Va]]. rewrite Dx in Va.
    exists b, c. split; [exact Eb|split; [reflexivity|]]. apply (translation_sound H C HC d op a b v c Va Ec). exact Hc.
Qed.

Lemma tr_member_sound lits : forall (st st' : dst (V:=V) (Rust:=Rust)) d x cs rho sigma,
  tr_member rvar N0 st d x lits = NOk (cs, st') -> incl (ds_caps st') dcs -> dv x = Some d -> encr rho sigma ->
  (any_P (constraint_den H h1 sigma) cs <-> constraint_den H h0 rho (Member (TVar x) lits)).
Proof.
  induction lits as [|v lits IH]; intros st st' d x cs rho sigma E I Dx Er; cbn [tr_member] in E.
  - inversion E; subst. cbn [any_P constraint_den]. split; [tauto|]. intros [a [_ [w [[] _]]]].
  - nbn E k Ek. nbn E r2 E2. inversion E; subst cs st'. destruct r2 as [cs2 st2]. simpl in *.
    assert (Ext2 := tr_member_ext rvar N0 _ _ _ _ _ E2). simpl in Ext2.
    assert (Ik : In (fst k, d, DExact, TLit v) (ds_caps st2)) by (apply (ext_incl _ _ Ext2); exact (new_cap_in _ _ _ _ _ _ Ek)).
    rewrite (IH _ _ _ _ _ _ _ E2 I Dx Er).
    rewrite (code_cmp rho sigma x d CEq (TLit v) st2 (fst k) Er Dx eq_refl I Ik).
    cbn [constraint_den term_value cmp_den]. split.
    + intros [[a [w [Ea [Ew Eq]]]]|[a [Ea [u [Hu Eq]]]]].
      * inversion Ew; subst. exists w. split; [exact Ea|]. exists w. split; [left|]; reflexivity.
      * exists a. split; [exact Ea|]. exists u. split; [right; exact Hu|exact Eq].
    + intros [a [Ea [u [[Hu|Hu] Eq]]]].
      * left. exists a, v. split; [exact Ea|split; [reflexivity|congruence]].
      * right. exists a. split; [exact Ea|]. exists u. auto.
Qed.

Definition cons_ok (c : constraint V Rust) : Prop :=
  forall (st st' : dst (V:=V) (Rust:=Rust)) cs rho sigma,
    tr_cons rvar dv N0 st c = NOk (cs, st') -> incl (ds_caps st') dcs -> cavoid H D c = true -> encr rho sigma ->
    (all_P (constraint_den H h1 sigma) cs <-> constraint_den H h0 rho c).

Lemma cons_ext_all (b : list (constraint V Rust)) :
  Forall (fun c => forall st r, tr_cons rvar dv N0 st c = NOk r -> ext st (snd r)) b.
Proof. apply Forall_forall. intros c _. apply tr_cons_ext. Qed.

Lemma tr_conj_sound b : Forall cons_ok b ->
  forall (st st' : dst (V:=V) (Rust:=Rust)) cs rho sigma,
    tr_conj_with (tr_cons rvar dv N0) st b = NOk (cs, st') -> incl (ds_caps st') dcs ->
    forallb (cavoid H D) b = true -> encr rho sigma ->
    (all_P (constraint_den H h1 sigma) cs <-> all_P (constraint_den H h0 rho) b).
Proof.
  induction b as [|c b IH]; intros Hb st st' cs rho sigma E I Ha Er; cbn [tr_conj_with] in E.
  - inversion E; subst. simpl. tauto.
  - inversion Hb as [|? ? Hc Hb']; subst. cbn [forallb] in Ha. apply andb_true_iff in Ha as [Ha1 Ha2].
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. destruct r1 as [cs1 st1], r2 as [cs2 st2]. simpl in *.
    assert (X2 := tr_conj_ext _ b (cons_ext_all b) st1 (cs2, st2) E2). simpl in X2.
    assert (I1 : incl (ds_caps st1) dcs) by exact (incl_tran (ext_incl _ _ X2) I).
    rewrite all_P_app, (Hc st st1 cs1 rho sigma E1 I1 Ha1 Er), (IH Hb' st1 st2 cs2 rho sigma E2 I Ha2 Er).
    cbn [all_P]. tauto.
Qed.

Lemma tr_disj_sound bs : Forall (Forall cons_ok) bs ->
  forall (st st' : dst (V:=V) (Rust:=Rust)) bs' rho sigma,
    tr_disj_with (tr_cons rvar dv N0) st bs = NOk (bs', st') -> incl (ds_caps st') dcs ->
    forallb (forallb (cavoid H D)) bs = true -> encr rho sigma ->
    (any_P (all_P (constraint_den H h1 sigma)) bs' <-> any_P (all_P (constraint_den H h0 rho)) bs).
Proof.
  induction bs as [|b bs IH]; intros Hbs st st' bs' rho sigma E I Ha Er; cbn [tr_disj_with] in E.
  - inversion E; subst. simpl. tauto.
  - inversion Hbs as [|? ? Hb Hbs']; subst. cbn [forallb] in Ha. apply andb_true_iff in Ha as [Ha1 Ha2].
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. destruct r1 as [cs1 st1], r2 as [bs2 st2]. simpl in *.
    assert (X2 := tr_disj_ext _ bs (proj2 (Forall_forall _ _) (fun b _ => cons_ext_all b)) st1 (bs2, st2) E2).
    simpl in X2.
    assert (I1 : incl (ds_caps st1) dcs) by exact (incl_tran (ext_incl _ _ X2) I).
    cbn [any_P]. rewrite (tr_conj_sound b Hb st st1 cs1 rho sigma E1 I1 Ha1 Er),
      (IH Hbs' st1 st2 bs2 rho sigma E2 I Ha2 Er). tauto.
Qed.

Ltac dflt E Er Ha :=
  let Ef := fresh "Ef" in
  destruct (cdom_free dv _) eqn:Ef; [inversion E; subst; cbn [all_P]; rewrite (cons_same _ _ _ Er Ef Ha); tauto|discriminate].

Lemma tr_cons_sound c : cons_ok c.
Proof.
  induction c as [l op r0|t lo hi|t lits|bs IH] using constraint_ind'; unfold cons_ok;
    intros st st' cs rho sigma E I Ha Er; cbn [tr_cons] in E.
  - destruct l as [x|v|e]; [|dflt E Er Ha|dflt E Er Ha].
    destruct (dv x) as [d|] eqn:Dx.
    + destruct (is_var r0) eqn:Vr.
      * destruct r0 as [y| |]; try discriminate.
        destruct (odom_eqb (dv y) (Some d) && _) eqn:Eb; [|discriminate]. inversion E; subst.
        apply andb_true_iff in Eb as [Ey Eop]. apply odom_eqb_eq in Ey.
        assert (Op : op = CEq \/ op = CNe) by (destruct op; try discriminate; auto).
        cbn [all_P]. rewrite (varvar _ _ x y op Er ltac:(congruence) Op). tauto.
      * nbn E k Ek. inversion E; subst. cbn [all_P].
        rewrite (code_cmp rho sigma x d op r0 (snd k) (fst k) Er Dx Vr I (new_cap_in _ _ _ _ _ _ Ek)). tauto.
    + destruct (tdom_free dv r0) eqn:Fr; [|discriminate]. inversion E; subst. cbn [all_P].
      assert (Ef : cdom_free dv (Compare (TVar x) op r0) = true)
        by (cbn [cdom_free tdom_free]; unfold isdom; rewrite Dx, Fr; reflexivity).
      rewrite (cons_same _ _ _ Er Ef Ha). tauto.
  - destruct t as [x|v|e]; [|dflt E Er Ha|dflt E Er Ha].
    destruct (dv x) as [d|] eqn:Dx; [|dflt E Er Ha].
    destruct (negb (is_var lo) && negb (is_var hi)) eqn:Eb; [|discriminate].
    apply andb_true_iff in Eb as [Blo Bhi]. apply negb_true_iff in Blo, Bhi.
    nbn E k1 E1. nbn E k2 E2. inversion E; subst.
    assert (X2 := new_cap_ext N0 _ _ _ _ _ E2).
    assert (I1 : In (fst k1, d, DLower, lo) (ds_caps (snd k2)))
      by (apply (ext_incl _ _ X2); exact (new_cap_in _ _ _ _ _ _ E1)).
    assert (I2 := new_cap_in _ _ _ _ _ _ E2).
    pose proof (code_cmp rho sigma x d CGe lo (snd k2) (fst k1) Er Dx Blo I I1) as Q1.
    pose proof (code_cmp rho sigma x d CLe hi (snd k2) (fst k2) Er Dx Bhi I I2) as Q2.
    cbn [translation fst snd] in Q1, Q2. cbn [all_P]. rewrite Q1, Q2.
    cbn [constraint_den term_value cmp_den]. split.
    + intros [[a [l [Ea [El Hl]]]] [[a' [u [Ea' [Eu Hu]]]] _]]. rewrite Ea in Ea'. inversion Ea'; subst.
      exists a', l, u. auto.
    + intros [a [l [u [Ea [El [Eu [Hl Hu]]]]]]]. split; [exists a, l; auto|split; [exists a, u; auto|exact Logic.I]].
  - destruct t as [x|v|e]; [|dflt E Er Ha|dflt E Er Ha].
    destruct (dv x) as [d|] eqn:Dx.
    + nbn E r1 E1. inversion E; subst. destruct r1 as [ms st1]. simpl in *.
      rewrite <- (tr_member_sound lits st _ d x ms rho sigma E1 I Dx Er).
      destruct ms as [|m1 [|m2 ms]]; [cbn [all_P any_P constraint_den]; tauto|cbn [all_P any_P]; tauto|].
      cbn [all_P constraint_den any_P]. rewrite any_all_single. tauto.
    + inversion E; subst. cbn [all_P].
      assert (Ef : cdom_free dv (Member (V:=V) (Rust:=Rust) (TVar x) lits) = true)
        by (cbn [cdom_free tdom_free]; unfold isdom; rewrite Dx; reflexivity).
      rewrite (cons_same _ _ _ Er Ef Ha). tauto.
  - nbn E r1 E1. inversion E; subst. destruct r1 as [bs' st1]. simpl in *. cbn [all_P constraint_den].
    cbn [cavoid] in Ha. rewrite (tr_disj_sound bs IH st st1 bs' rho sigma E1 I Ha Er). tauto.
Qed.


Lemma find_lit_spec caps d v k :
  find_lit H caps d v = Some k -> exists w, In (k, d, DExact, TLit w) caps /\ v = w.
Proof.
  induction caps as [|[[[k' d'] f] t] caps IH]; cbn [find_lit]; [discriminate|].
  destruct (String.eqb d d' && _ && _) eqn:B.
  - intros E. inversion E; subst. rewrite !andb_true_iff in B. destruct B as [[Bd Bf] Bt].
    apply String.eqb_eq in Bd. subst. destruct f; try discriminate. destruct t as [|w|]; try discriminate.
    apply (v_eqb_spec H) in Bt. subst. exists w. split; [left; reflexivity|reflexivity].
  - intros E. destruct (IH E) as [w [Hw Ew]]. exists w. split; [right; exact Hw|exact Ew].
Qed.

(** The code reference of a recorded literal. *)
Lemma lit_code (st : dst (V:=V) (Rust:=Rust)) k d v a b :
  incl (ds_caps st) dcs -> In (k, d, DExact, TLit v) (ds_caps st) -> encv C (Some d) a b ->
  (rust_value H (rvar k) (lookup h1) = Some b <-> v = a).
Proof.
  intros I Hin [P Ea]. destruct (code_value st k d DExact (TLit v) I Hin) as [v' [c [Ev [Ec Ek]]]].
  cbn [term_value] in Ev. inversion Ev; subst v'. rewrite Ek. destruct HC as [Hx _].
  pose proof (Hx d a v b c P Ea Ec) as Q. split; intros Eq.
  - inversion Eq as [Eq']. symmetry. apply Q. symmetry. exact Eq'.
  - f_equal. symmetry. apply Q. symmetry. exact Eq.
Qed.

Lemma atom_avars args args' (st st' : dst (V:=V) (Rust:=Rust)) ds :
  tr_atom H rvar dv N0 st args ds = NOk (args', st') ->
  flat_map (fun a => match a with CQ.AVar x => [x] | _ => [] end) args' =
  flat_map (fun a => match a with CQ.AVar x => [x] | _ => [] end) args.
Proof.
  revert st st' ds args'. induction args as [|a args IH]; intros st st' ds args' E; cbn [tr_atom] in E.
  - inversion E; reflexivity.
  - nbn E r1 E1. nbn E r2 E2. inversion E; subst. destruct r1 as [a1 st1], r2 as [as2 st2]. simpl.
    rewrite (IH _ _ _ _ E2). f_equal.
    revert E1. destruct a as [x|v|e]; destruct (hd None ds) as [d|]; intros E1; simpl in E1;
      try (destruct (odom_eqb _ _); [inversion E1; reflexivity|discriminate]);
      try (inversion E1; reflexivity); try discriminate.
    destruct (find_lit H (ds_caps st) d v); [inversion E1; reflexivity|].
    nbn E1 k Ek. inversion E1. reflexivity.
Qed.

Lemma tr_atom_sound args : forall (st st' : dst (V:=V) (Rust:=Rust)) ds args' (u' u : list V) rho sigma,
  tr_atom H rvar dv N0 st args ds = NOk (args', st') -> incl (ds_caps st') dcs ->
  forallb (fun a => match a with CQ.AClosed e => disjointb (rust_fv H e) D | _ => true end) args = true ->
  encr rho sigma -> enct C ds u' u ->
  (forall r', CQ.atom_den H h1 args' u sigma r' -> exists r, CQ.atom_den H h0 args u' rho r /\ encr r r') /\
  (forall r, CQ.atom_den H h0 args u' rho r -> exists r', CQ.atom_den H h1 args' u sigma r' /\ encr r r').
Proof.
  induction args as [|a args IH]; intros st st' ds args' u' u rho sigma E I Ha Er Et; cbn [tr_atom] in E.
  - inversion E; subst.
    destruct u' as [|a0 u'], u as [|b0 u]; cbn [enct] in Et; try contradiction; cbn [CQ.atom_den];
      split; intros r Hr; try contradiction; subst; eexists; split; try reflexivity; exact Er.
  - nbn E r1 E1. nbn E r2 E2. inversion E; subst. destruct r1 as [a1 st1], r2 as [as2 st2]. simpl in *.
    cbn [forallb] in Ha. apply andb_true_iff in Ha as [Ha0 Ha].
    assert (X2 := tr_atom_ext H rvar dv N0 args st1 (tl ds) (as2, st2) E2). simpl in X2.
    assert (I1 : incl (ds_caps st1) dcs) by exact (incl_tran (ext_incl _ _ X2) I).
    destruct u' as [|a0 u'], u as [|b0 u]; cbn [enct] in Et; try contradiction.
    { destruct a1; destruct a; cbn [CQ.atom_den]; split; intros r Hr; contradiction. }
    destruct Et as [Ev Et].
    pose proof (IH st1 st2 (tl ds) as2 u' u) as IHa.
    revert E1 Ev. destruct a as [x|v|e]; destruct (hd None ds) as [d|] eqn:Hd; intros E1 Ev; simpl in E1.
    + destruct (odom_eqb (dv x) (Some d)) eqn:Eo; [|discriminate]. inversion E1; subst.
      apply odom_eqb_eq in Eo. rewrite <- Eo in Ev. cbn [CQ.atom_den]. split.
      * intros r' [[Eb Hr]|[Eb Hr]].
        -- destruct (encr_some_r _ _ _ _ Er Eb) as [a' [Ea' Va']].
           rewrite (encv_inj H C HC _ _ _ _ Va' Ev) in Ea'.
           destruct (proj1 (IHa rho sigma E2 I Ha Er Et) r' Hr) as [r [Hr0 Err]]. exists r. split; auto.
        -- assert (Ea : lookup rho x = None) by (apply (encr_none _ _ _ Er); exact Eb).
           destruct (proj1 (IHa _ _ E2 I Ha (encr_update _ _ _ _ _ Er Ev) Et) r' Hr) as [r [Hr0 Err]].
           exists r. split; auto.
      * intros r [[Ea Hr]|[Ea Hr]].
        -- destruct (encr_some _ _ _ _ Er Ea) as [b' [Eb' Vb']].
           rewrite (encv_fun C _ _ _ _ Vb' Ev) in Eb'.
           destruct (proj2 (IHa rho sigma E2 I Ha Er Et) r Hr) as [r' [Hr0 Err]]. exists r'. split; auto.
        -- assert (Eb : lookup sigma x = None) by (apply (encr_none _ _ _ Er); exact Ea).
           destruct (proj2 (IHa _ _ E2 I Ha (encr_update _ _ _ _ _ Er Ev) Et) r Hr) as [r' [Hr0 Err]].
           exists r'. split; auto.
    + destruct (odom_eqb (dv x) None) eqn:Eo; [|discriminate]. inversion E1; subst.
      apply odom_eqb_eq in Eo. rewrite <- Eo in Ev. cbn [CQ.atom_den]. split.
      * intros r' [[Eb Hr]|[Eb Hr]].
        -- destruct (encr_some_r _ _ _ _ Er Eb) as [a' [Ea' Va']].
           rewrite (encv_inj H C HC _ _ _ _ Va' Ev) in Ea'.
           destruct (proj1 (IHa rho sigma E2 I Ha Er Et) r' Hr) as [r [Hr0 Err]]. exists r. split; auto.
        -- assert (Ea : lookup rho x = None) by (apply (encr_none _ _ _ Er); exact Eb).
           destruct (proj1 (IHa _ _ E2 I Ha (encr_update _ _ _ _ _ Er Ev) Et) r' Hr) as [r [Hr0 Err]].
           exists r. split; auto.
      * intros r [[Ea Hr]|[Ea Hr]].
        -- destruct (encr_some _ _ _ _ Er Ea) as [b' [Eb' Vb']].
           rewrite (encv_fun C _ _ _ _ Vb' Ev) in Eb'.
           destruct (proj2 (IHa rho sigma E2 I Ha Er Et) r Hr) as [r' [Hr0 Err]]. exists r'. split; auto.
        -- assert (Eb : lookup sigma x = None) by (apply (encr_none _ _ _ Er); exact Ea).
           destruct (proj2 (IHa _ _ E2 I Ha (encr_update _ _ _ _ _ Er Ev) Et) r Hr) as [r' [Hr0 Err]].
           exists r'. split; auto.
    + assert (Hk : exists k, a1 = CQ.AClosed (rvar k) /\ In (k, d, DExact, TLit v) (ds_caps st1)).
      { destruct (find_lit H (ds_caps st) d v) as [k|] eqn:Ef.
        - inversion E1; subst. destruct (find_lit_spec _ _ _ _ Ef) as [w [Hw ->]]. exists k. auto.
        - nbn E1 k Ek. inversion E1; subst. exists (fst k). split; [reflexivity|exact (new_cap_in _ _ _ _ _ _ Ek)]. }
      destruct Hk as [k [-> Hk]].
      pose proof (lit_code st1 k d v a0 b0 I1 Hk Ev) as Q.
      cbn [CQ.atom_den]. split.
      * intros r' [Eb Hr]. destruct (proj1 (IHa rho sigma E2 I Ha Er Et) r' Hr) as [r [Hr0 Err]].
        exists r. split; [split; [apply Q; exact Eb|exact Hr0]|exact Err].
      * intros r [Ea Hr]. destruct (proj2 (IHa rho sigma E2 I Ha Er Et) r Hr) as [r' [Hr0 Err]].
        exists r'. split; [split; [apply Q; exact Ea|exact Hr0]|exact Err].
    + inversion E1; subst. cbn [encv] in Ev. subst b0. cbn [CQ.atom_den]. split.
      * intros r' [Eb Hr]. destruct (proj1 (IHa rho sigma E2 I Ha Er Et) r' Hr) as [r [Hr0 Err]].
        exists r. auto.
      * intros r [Ea Hr]. destruct (proj2 (IHa rho sigma E2 I Ha Er Et) r Hr) as [r' [Hr0 Err]].
        exists r'. auto.
    + discriminate.
    + inversion E1; subst. cbn [encv] in Ev. subst b0. cbn [CQ.atom_den]. rewrite (host_same e Ha0). split.
      * intros r' [Eb Hr]. destruct (proj1 (IHa rho sigma E2 I Ha Er Et) r' Hr) as [r [Hr0 Err]].
        exists r. auto.
      * intros r [Ea Hr]. destruct (proj2 (IHa rho sigma E2 I Ha Er Et) r Hr) as [r' [Hr0 Err]].
        exists r'. auto.
Qed.

Lemma tr_neg_sound args : forall (st st' : dst (V:=V) (Rust:=Rust)) ds args' (u' u : list V) rho sigma,
  tr_neg rvar dv N0 st args ds = NOk (args', st') -> incl (ds_caps st') dcs ->
  forallb (fun a => match a with CQ.NTerm t => tavoid H D t | CQ.NWild => true end) args = true ->
  encr rho sigma -> enct C ds u' u ->
  (CQ.neg_den H h1 args' sigma u <-> CQ.neg_den H h0 args rho u').
Proof.
  induction args as [|a args IH]; intros st st' ds args' u' u rho sigma E I Ha Er Et; cbn [tr_neg] in E.
  - inversion E; subst.
    destruct u' as [|a0 u'], u as [|b0 u]; cbn [enct] in Et; try contradiction; cbn [CQ.neg_den]; tauto.
  - nbn E r1 E1. nbn E r2 E2. inversion E; subst. destruct r1 as [a1 st1], r2 as [as2 st2]. simpl in *.
    cbn [forallb] in Ha. apply andb_true_iff in Ha as [Ha0 Ha].
    assert (X2 := tr_neg_ext rvar dv N0 args st1 (tl ds) (as2, st2) E2). simpl in X2.
    assert (I1 : incl (ds_caps st1) dcs) by exact (incl_tran (ext_incl _ _ X2) I).
    destruct u' as [|a0 u'], u as [|b0 u]; cbn [enct] in Et; try contradiction.
    { revert E1. destruct a as [[x|v|e]|]; destruct (hd None ds); intros E1; simpl in E1;
        try (destruct (odom_eqb _ _); [|discriminate]); try (nbn E1 k Ek);
        inversion E1; subst; cbn [CQ.neg_den]; tauto. }
    destruct Et as [Ev Et].
    pose proof (IH st1 st2 (tl ds) as2 u' u rho sigma E2 I Ha Er Et) as IHa.
    revert E1 Ev Ha0. destruct a as [[x|v|e]|]; destruct (hd None ds) as [d|]; intros E1 Ev Ha0; simpl in E1.
    + destruct (odom_eqb (dv x) (Some d)) eqn:Eo; [|discriminate]. inversion E1; subst.
      apply odom_eqb_eq in Eo. rewrite <- Eo in Ev. cbn [CQ.neg_den term_value]. rewrite IHa. split.
      * intros [Eb Hr]. destruct (encr_some_r _ _ _ _ Er Eb) as [a' [Ea' Va']].
        rewrite (encv_inj H C HC _ _ _ _ Va' Ev) in Ea'. auto.
      * intros [Ea Hr]. destruct (encr_some _ _ _ _ Er Ea) as [b' [Eb' Vb']].
        rewrite (encv_fun C _ _ _ _ Vb' Ev) in Eb'. auto.
    + destruct (odom_eqb (dv x) None) eqn:Eo; [|discriminate]. inversion E1; subst.
      apply odom_eqb_eq in Eo. rewrite <- Eo in Ev. cbn [CQ.neg_den term_value]. rewrite IHa. split.
      * intros [Eb Hr]. destruct (encr_some_r _ _ _ _ Er Eb) as [a' [Ea' Va']].
        rewrite (encv_inj H C HC _ _ _ _ Va' Ev) in Ea'. auto.
      * intros [Ea Hr]. destruct (encr_some _ _ _ _ Er Ea) as [b' [Eb' Vb']].
        rewrite (encv_fun C _ _ _ _ Vb' Ev) in Eb'. auto.
    + nbn E1 k Ek. inversion E1; subst. assert (Hk := new_cap_in _ _ _ _ _ _ Ek).
      cbn [CQ.neg_den term_value code_ref]. rewrite IHa.
      rewrite (lit_code (snd k) (fst k) d v a0 b0 I1 Hk Ev). split; intros [Ea Hr]; split; auto; congruence.
    + inversion E1; subst. cbn [encv] in Ev. subst b0. cbn [CQ.neg_den term_value]. rewrite IHa. tauto.
    + nbn E1 k Ek. inversion E1; subst. assert (Hk := new_cap_in _ _ _ _ _ _ Ek).
      destruct (code_value (snd k) (fst k) d DExact (TClosed e) I1 Hk) as [v [c [Et0 [Ec Ek0]]]].
      destruct Ev as [P Ea]. destruct HC as [Hx _].
      cbn [CQ.neg_den term_value code_ref]. cbn [term_value] in Et0. rewrite IHa, Ek0, Et0.
      pose proof (Hx d a0 v b0 c P Ea Ec) as Q.
      split; intros [Eq Hr]; split; auto; injection Eq as Eq; f_equal; symmetry; apply Q; symmetry; exact Eq.
    + inversion E1; subst. cbn [encv] in Ev. subst b0. cbn [CQ.neg_den term_value].
      cbn [tavoid] in Ha0. rewrite (host_same e Ha0), IHa. tauto.
    + inversion E1; subst. cbn [CQ.neg_den]. exact IHa.
    + inversion E1; subst. cbn [CQ.neg_den]. exact IHa.
Qed.

Lemma mem_app x a b : mem x (a ++ b) = mem x a || mem x b.
Proof. unfold mem. apply existsb_app. Qed.

Lemma F2_in_r {A B} (R : A -> B -> Prop) l l' y : Forall2 R l l' -> In y l' -> exists x, In x l /\ R x y.
Proof.
  induction 1 as [|a b l l' Hab _ IH]; [intros []|]. intros [<-|Hy]; [exists a; split; [left; reflexivity|exact Hab]|].
  destruct (IH Hy) as [x [Hx Rx]]. exists x. split; [right; exact Hx|exact Rx].
Qed.

Lemma F2_in_l {A B} (R : A -> B -> Prop) l l' x : Forall2 R l l' -> In x l -> exists y, In y l' /\ R x y.
Proof.
  induction 1 as [|a b l l' Hab _ IH]; [intros []|]. intros [<-|Hx]; [exists b; split; [left; reflexivity|exact Hab]|].
  destruct (IH Hx) as [y [Hy Ry]]. exists y. split; [right; exact Hy|exact Ry].
Qed.

Definition body_rel (b b' : list (CQ.item V Rust)) : Prop :=
  flat_map CQ.item_binders b' = flat_map CQ.item_binders b /\
  forall rho sigma, encr rho sigma ->
    (forall r', CQ.kleisli (CQ.item_den H S h1) b' sigma r' -> exists r, CQ.kleisli (CQ.item_den H L h0) b rho r /\ encr r r') /\
    (forall r, CQ.kleisli (CQ.item_den H L h0) b rho r -> exists r', CQ.kleisli (CQ.item_den H S h1) b' sigma r' /\ encr r r').

Definition item_ok (i : CQ.item V Rust) : Prop :=
  forall (st st' : dst (V:=V) (Rust:=Rust)) i', tr_item H rvar dv cols rels N0 st i = NOk (i', st') ->
  incl (ds_caps st') dcs -> iavoid H D i = true ->
  CQ.item_binders i' = CQ.item_binders i /\
  forall rho sigma, encr rho sigma ->
    (forall r', CQ.item_den H S h1 i' sigma r' -> exists r, CQ.item_den H L h0 i rho r /\ encr r r') /\
    (forall r, CQ.item_den H L h0 i rho r -> exists r', CQ.item_den H S h1 i' sigma r' /\ encr r r').

Lemma tr_body_sound b : Forall item_ok b ->
  forall (st st' : dst (V:=V) (Rust:=Rust)) b', tr_body_with (tr_item H rvar dv cols rels N0) st b = NOk (b', st') ->
  incl (ds_caps st') dcs -> forallb (iavoid H D) b = true -> body_rel b b'.
Proof.
  induction b as [|i b IH]; intros Hb st st' b' E I Ha; cbn [tr_body_with] in E.
  - inversion E; subst. split; [reflexivity|]. intros rho sigma Er. cbn [CQ.kleisli].
    split; [intros r' ->; exists rho; auto|intros r ->; exists sigma; auto].
  - inversion Hb as [|? ? Hi Hb']; subst. cbn [forallb] in Ha. apply andb_true_iff in Ha as [Ha1 Ha2].
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. destruct r1 as [i1 st1], r2 as [b2 st2]. simpl in *.
    assert (X2 := tr_body_item_ext H rvar dv cols rels N0 b st1 (b2, st2) E2). simpl in X2.
    assert (I1 : incl (ds_caps st1) dcs) by exact (incl_tran (ext_incl _ _ X2) I).
    destruct (Hi st st1 i1 E1 I1 Ha1) as [Bi Si].
    destruct (IH Hb' st1 st2 b2 E2 I Ha2) as [Bb Sb].
    split; [cbn [flat_map]; rewrite Bi, Bb; reflexivity|].
    intros rho sigma Er. cbn [CQ.kleisli]. split.
    + intros r' [m' [Hm' Hk']]. destruct (proj1 (Si rho sigma Er) m' Hm') as [m [Hm Em]].
      destruct (proj1 (Sb m m' Em) r' Hk') as [r [Hk Er']]. exists r. split; [exists m; auto|exact Er'].
    + intros r [m [Hm Hk]]. destruct (proj2 (Si rho sigma Er) m Hm) as [m' [Hm' Em]].
      destruct (proj2 (Sb m m' Em) r Hk) as [r' [Hk' Er']]. exists r'. split; [exists m'; auto|exact Er'].
Qed.

Lemma tr_branches_sound bs : Forall (Forall item_ok) bs ->
  forall (st st' : dst (V:=V) (Rust:=Rust)) bs', tr_branches_with (tr_item H rvar dv cols rels N0) st bs = NOk (bs', st') ->
  incl (ds_caps st') dcs -> forallb (forallb (iavoid H D)) bs = true -> Forall2 body_rel bs bs'.
Proof.
  induction bs as [|b bs IH]; intros Hbs st st' bs' E I Ha; cbn [tr_branches_with] in E.
  - inversion E; subst. constructor.
  - inversion Hbs as [|? ? Hb Hbs']; subst. cbn [forallb] in Ha. apply andb_true_iff in Ha as [Ha1 Ha2].
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. destruct r1 as [b1 st1], r2 as [bs2 st2]. simpl in *.
    assert (X2 := tr_branches_ext _ bs (proj2 (Forall_forall _ _) (fun b _ => proj2 (Forall_forall _ _)
                    (fun i _ => tr_item_ext H rvar dv cols rels N0 i))) st1 (bs2, st2) E2). simpl in X2.
    assert (I1 : incl (ds_caps st1) dcs) by exact (incl_tran (ext_incl _ _ X2) I).
    constructor; [exact (tr_body_sound b Hb st st1 b1 E1 I1 Ha1)|exact (IH Hbs' st1 st2 bs2 E2 I Ha2)].
Qed.

Lemma binders_map bs bs' : Forall2 body_rel bs bs' ->
  map (flat_map CQ.item_binders) bs' = map (flat_map CQ.item_binders) bs.
Proof. induction 1 as [|b b' bs bs' [B _] _ IH]; simpl; [reflexivity|rewrite B, IH; reflexivity]. Qed.

Lemma keep_same rho sigma bs bs' : encr rho sigma -> Forall2 body_rel bs bs' ->
  forall x, mem x (CQ.block_keep rho bs) = mem x (CQ.block_keep sigma bs').
Proof.
  intros Er F x. unfold CQ.block_keep. rewrite !mem_app, (mem_dom_encr _ _ x Er), (binders_map _ _ F). reflexivity.
Qed.

Lemma first_sim (P Q : list (CQ.item V Rust) -> row V -> Prop) bs bs' :
  Forall2 (fun b b' => (forall y', Q b' y' -> exists y, P b y /\ encr y y') /\
                       (forall y, P b y -> exists y', Q b' y' /\ encr y y')) bs bs' ->
  (forall y', first_P Q bs' y' -> exists y, first_P P bs y /\ encr y y') /\
  (forall y, first_P P bs y -> exists y', first_P Q bs' y' /\ encr y y').
Proof.
  induction 1 as [|b b' bs bs' [F1 F2] _ [IH1 IH2]]; cbn [first_P]; [split; intros ? []|split].
  - intros y' [Hq|[Hn Hr]].
    + destruct (F1 y' Hq) as [y [Hp E]]. exists y. auto.
    + destruct (IH1 y' Hr) as [y [Hp E]]. exists y. split; [right; split; [|exact Hp]|exact E].
      intros z Hz. destruct (F2 z Hz) as [z' [Hz' _]]. exact (Hn z' Hz').
  - intros y [Hp|[Hn Hr]].
    + destruct (F2 y Hp) as [y' [Hq E]]. exists y'. auto.
    + destruct (IH2 y Hr) as [y' [Hq E]]. exists y'. split; [right; split; [|exact Hq]|exact E].
      intros z' Hz'. destruct (F1 z' Hz') as [z [Hz _]]. exact (Hn z Hz).
Qed.

Lemma tr_item_sound i : item_ok i.
Proof.
  induction i as [R args|R args|e|c|e|x e|x e|k bs IH] using CQ.item_ind'; unfold item_ok;
    intros st st' i' E I Ha; cbn [tr_item] in E; cbn [iavoid] in Ha.
  - destruct (mem R rels) eqn:Mr; [|discriminate]. apply mem_In in Mr.
    nbn E r1 E1. inversion E; subst. destruct r1 as [args' st1]. simpl in *.
    split; [cbn [CQ.item_binders]; exact (atom_avars _ _ _ _ _ E1)|].
    destruct (Hst R Mr) as [tsL [tsS [EL [ES [HS HL]]]]].
    intros rho sigma Er. cbn [CQ.item_den]. split.
    + intros r' [ts [Ets [u [Hu Hat]]]]. rewrite ES in Ets. inversion Ets; subst ts.
      destruct (HS u Hu) as [u' [Hu' Et]].
      destruct (proj1 (tr_atom_sound args st _ (cols R) args' u' u rho sigma E1 I Ha Er Et) r' Hat) as [r [Hr Err]].
      exists r. split; [exists tsL; split; [exact EL|exists u'; auto]|exact Err].
    + intros r [ts [Ets [u' [Hu' Hat]]]]. rewrite EL in Ets. inversion Ets; subst ts.
      destruct (HL u' Hu') as [u [Hu Et]].
      destruct (proj2 (tr_atom_sound args st _ (cols R) args' u' u rho sigma E1 I Ha Er Et) r Hat) as [r' [Hr Err]].
      exists r'. split; [exists tsS; split; [exact ES|exists u; auto]|exact Err].
  - destruct (mem R rels) eqn:Mr; [|discriminate]. apply mem_In in Mr.
    nbn E r1 E1. inversion E; subst. destruct r1 as [args' st1]. simpl in *.
    split; [reflexivity|].
    destruct (Hst R Mr) as [tsL [tsS [EL [ES [HS HL]]]]].
    intros rho sigma Er.
    assert (Q : (exists u, In u tsS /\ CQ.neg_den H h1 args' sigma u) <->
                (exists u', In u' tsL /\ CQ.neg_den H h0 args rho u')).
    { split.
      - intros [u [Hu Hn]]. destruct (HS u Hu) as [u' [Hu' Et]]. exists u'. split; auto.
        apply (tr_neg_sound args st _ (cols R) args' u' u rho sigma E1 I Ha Er Et). exact Hn.
      - intros [u' [Hu' Hn]]. destruct (HL u' Hu') as [u [Hu Et]]. exists u. split; auto.
        apply (tr_neg_sound args st _ (cols R) args' u' u rho sigma E1 I Ha Er Et). exact Hn. }
    cbn [CQ.item_den]. split.
    + intros r' [ts [Ets [-> Hn]]]. rewrite ES in Ets. inversion Ets; subst ts.
      exists rho. split; [exists tsL; split; [exact EL|split; [reflexivity|]]|exact Er].
      intros Cx. apply Hn. apply Q. exact Cx.
    + intros r [ts [Ets [-> Hn]]]. rewrite EL in Ets. inversion Ets; subst ts.
      exists sigma. split; [exists tsS; split; [exact ES|split; [reflexivity|]]|exact Er].
      intros Cx. apply Hn. apply Q. exact Cx.
  - destruct e as [x [y|v]].
    + destruct (odom_eqb (dv x) (dv y)) eqn:Eo; [|discriminate]. inversion E; subst. apply odom_eqb_eq in Eo.
      split; [reflexivity|]. intros rho sigma Er. cbn [CQ.item_den equality_den eq_value_of eq_left eq_right].
      split.
      * intros r' [-> [b [Ebx Eby]]]. destruct (encr_some_r _ _ _ _ Er Ebx) as [a [Eax Vx]].
        destruct (encr_some_r _ _ _ _ Er Eby) as [a' [Eay Vy]]. rewrite <- Eo in Vy.
        rewrite (encv_inj H C HC _ _ _ _ Vy Vx) in Eay. exists rho. split; [split; [reflexivity|exists a; auto]|exact Er].
      * intros r [-> [a [Eax Eay]]]. destruct (encr_some _ _ _ _ Er Eax) as [b [Ebx Vx]].
        destruct (encr_some _ _ _ _ Er Eay) as [b' [Eby Vy]]. rewrite <- Eo in Vy.
        rewrite (encv_fun C _ _ _ _ Vy Vx) in Eby. exists sigma. split; [split; [reflexivity|exists b; auto]|exact Er].
    + destruct (dv x) as [d|] eqn:Dx.
      * nbn E k Ek. inversion E; subst. split; [reflexivity|]. intros rho sigma Er.
        pose proof (code_cmp rho sigma x d CEq (TLit v) (snd k) (fst k) Er Dx eq_refl I (new_cap_in _ _ _ _ _ _ Ek)) as Q.
        cbn [translation fst snd] in Q. cbn [CQ.item_den equality_den eq_value_of eq_left eq_right]. split.
        -- intros r' [-> Hc]. apply Q in Hc. cbn [constraint_den term_value cmp_den] in Hc.
           destruct Hc as [a [b [Ea [Eb Eab]]]]. subst. exists rho. split; [split; [reflexivity|exists b; auto]|exact Er].
        -- intros r [-> [a [Ea Ev]]]. exists sigma. split; [split; [reflexivity|]|exact Er].
           apply Q. cbn [constraint_den term_value cmp_den]. exists a, a. auto.
      * inversion E; subst. split; [reflexivity|]. intros rho sigma Er.
        cbn [CQ.item_den]. unfold equality_den, eq_value_of. cbn [eq_left eq_right]. rewrite (encr_plain _ _ x Er Dx).
        split; intros r [-> Hq]; eexists; split; [split; [reflexivity|exact Hq]|exact Er|split; [reflexivity|exact Hq]|exact Er].
  - nbn E r1 E1. inversion E; subst. destruct r1 as [cs st1]. simpl in *.
    split; [destruct cs as [|c1 [|c2 cs]]; reflexivity|].
    intros rho sigma Er. pose proof (tr_cons_sound c st st1 cs rho sigma E1 I Ha Er) as Q.
    assert (W : forall r', CQ.item_den H S h1 (where_of cs) sigma r' <-> r' = sigma /\ all_P (constraint_den H h1 sigma) cs).
    { intros r'. destruct cs as [|c1 [|c2 cs]]; cbn [where_of CQ.item_den constraint_den any_P all_P]; tauto. }
    cbn [CQ.item_den]. split.
    + intros r' Hr'. apply W in Hr' as [-> Hc]. exists rho. split; [split; [reflexivity|apply Q; exact Hc]|exact Er].
    + intros r [-> Hc]. exists sigma. split; [apply W; split; [reflexivity|apply Q; exact Hc]|exact Er].
  - destruct (pure H dv e) eqn:Pe; [|discriminate]. inversion E; subst. split; [reflexivity|].
    intros rho sigma Er. cbn [CQ.item_den]. rewrite (proj1 (proj2 (env_same e rho sigma Er Pe Ha))).
    split; intros r [-> Ht]; eexists; split; [split; [reflexivity|exact Ht]|exact Er|split; [reflexivity|exact Ht]|exact Er].
  - destruct (negb (isdom dv x) && pure H dv e) eqn:Pe; [|discriminate]. apply andb_true_iff in Pe as [Nx Pe].
    assert (Dx : dv x = None) by (unfold isdom in Nx; destruct (dv x); [discriminate|reflexivity]).
    inversion E; subst. split; [reflexivity|]. intros rho sigma Er. cbn [CQ.item_den].
    rewrite (proj1 (env_same e rho sigma Er Pe Ha)).
    assert (U : forall v, encr (update rho x v) (update sigma x v))
      by (intros v; apply encr_update; [exact Er|rewrite Dx; reflexivity]).
    split; intros r [v [Ev ->]]; eexists; split; [exists v; split; [exact Ev|reflexivity]|apply U|
                                                   exists v; split; [exact Ev|reflexivity]|apply U].
  - destruct (negb (isdom dv x) && pure H dv e) eqn:Pe; [|discriminate]. apply andb_true_iff in Pe as [Nx Pe].
    assert (Dx : dv x = None) by (unfold isdom in Nx; destruct (dv x); [discriminate|reflexivity]).
    inversion E; subst. split; [reflexivity|]. intros rho sigma Er. cbn [CQ.item_den].
    rewrite (proj2 (proj2 (env_same e rho sigma Er Pe Ha))).
    assert (U : forall v, encr (update rho x v) (update sigma x v))
      by (intros v; apply encr_update; [exact Er|rewrite Dx; reflexivity]).
    split; intros r [vs [v [Evs [Hv ->]]]]; eexists; split;
      [exists vs, v; auto|apply U|exists vs, v; auto|apply U].
  - nbn E r1 E1. inversion E; subst. destruct r1 as [bs' st1]. simpl in *.
    assert (F := tr_branches_sound bs IH st st1 bs' E1 I Ha).
    split; [cbn [CQ.item_binders]; rewrite (binders_map _ _ F); reflexivity|].
    intros rho sigma Er.
    assert (K : forall x, mem x (CQ.block_keep rho bs) = mem x (CQ.block_keep sigma bs'))
      by exact (keep_same rho sigma bs bs' Er F).
    assert (F' : Forall2 (fun b b' =>
               (forall y', CQ.kleisli (CQ.item_den H S h1) b' sigma y' -> exists y, CQ.kleisli (CQ.item_den H L h0) b rho y /\ encr y y') /\
               (forall y, CQ.kleisli (CQ.item_den H L h0) b rho y -> exists y', CQ.kleisli (CQ.item_den H S h1) b' sigma y' /\ encr y y'))
               bs bs')
      by (eapply Forall2_impl; [|exact F]; intros b b' Rb; exact (proj2 Rb rho sigma Er)).
    destruct k; cbn [CQ.item_den].
    + split.
      * intros r' [r1' [Hany ->]]. apply any_P_iff in Hany as [b' [Hb' Hk']].
        destruct (F2_in_r _ _ _ _ F' Hb') as [b [Hb [S1 _]]]. destruct (S1 r1' Hk') as [r1 [Hk Er1]].
        exists (restrict r1 (CQ.block_keep rho bs)). split.
        -- exists r1. split; [apply any_P_iff; eauto|reflexivity].
        -- apply encr_restrict; [exact Er1|exact K].
      * intros r [r1 [Hany ->]]. apply any_P_iff in Hany as [b [Hb Hk]].
        destruct (F2_in_l _ _ _ _ F' Hb) as [b' [Hb' [_ S2]]]. destruct (S2 r1 Hk) as [r1' [Hk' Er1]].
        exists (restrict r1' (CQ.block_keep sigma bs')). split.
        -- exists r1'. split; [apply any_P_iff; eauto|reflexivity].
        -- apply encr_restrict; [exact Er1|exact K].
    + destruct (first_sim _ _ bs bs' F') as [S1 S2]. split.
      * intros r' [r1' [Hf ->]]. destruct (S1 r1' Hf) as [r1 [Hf1 Er1]].
        exists (restrict r1 (CQ.block_keep rho bs)). split; [exists r1; auto|].
        apply encr_restrict; [exact Er1|exact K].
      * intros r [r1 [Hf ->]]. destruct (S2 r1 Hf) as [r1' [Hf1 Er1]].
        exists (restrict r1' (CQ.block_keep sigma bs')). split; [exists r1'; auto|].
        apply encr_restrict; [exact Er1|exact K].
Qed.
End Sim.

(** *** Every top-level binder is bound in an answer row *)

Section Binds.
Context {V Rust : Type} (H : Host V Rust) (db : database V) (h : row V).

Lemma common_mem x ls l : In x (CQ.common ls) -> In l ls -> In x l.
Proof.
  induction ls as [|l0 ls IH]; simpl; [tauto|]. intros Hx [<-|Hl].
  - destruct ls; auto. apply filter_In in Hx. tauto.
  - destruct ls as [|l1 ls]; [destruct Hl|]. apply filter_In in Hx as [_ Hx]. apply mem_In in Hx. auto.
Qed.

Lemma first_P_mem {A B} (P : A -> B -> Prop) l y : first_P P l y -> exists a, In a l /\ P a y.
Proof.
  induction l as [|a l IH]; simpl; [tauto|]. intros [Ha|[_ Hl]]; [exists a; auto|].
  destruct (IH Hl) as [b [Hb Pb]]. exists b. auto.
Qed.

Lemma atom_binds args : forall t (rho r : row V), CQ.atom_den H h args t rho r ->
  (forall x, lookup rho x <> None -> lookup r x <> None) /\
  (forall x, In x (flat_map (fun a => match a with CQ.AVar y => [y] | _ => [] end) args) -> lookup r x <> None).
Proof.
  induction args as [|a args IH]; intros [|v t] rho r Hd; [| |destruct a|destruct a];
    cbn [CQ.atom_den flat_map] in Hd |- *; try contradiction.
  - subst. split; [auto|intros x []].
  - destruct Hd as [[Ey Hd]|[Ey Hd]].
    + destruct (IH t rho r Hd) as [M B]. split; [exact M|].
      intros z [<-|Hz]; [apply M; congruence|exact (B z Hz)].
    + destruct (IH t (update rho x v) r Hd) as [M B]. split.
      * intros y Hy. apply M. rewrite NF.lookup_update. destruct (String.eqb y x); [discriminate|exact Hy].
      * intros y [<-|Hy]; [apply M; rewrite NF.lookup_update, String.eqb_refl; discriminate|exact (B y Hy)].
  - destruct Hd as [_ Hd]. exact (IH t rho r Hd).
  - destruct Hd as [_ Hd]. exact (IH t rho r Hd).
Qed.

Definition binds_ok (i : CQ.item V Rust) : Prop :=
  forall (rho r : row V), CQ.item_den H db h i rho r ->
    (forall x, lookup rho x <> None -> lookup r x <> None) /\
    (forall x, In x (CQ.item_binders i) -> lookup r x <> None).

Lemma kleisli_binds b : Forall binds_ok b ->
  forall (rho r : row V), CQ.kleisli (CQ.item_den H db h) b rho r ->
    (forall x, lookup rho x <> None -> lookup r x <> None) /\
    (forall x, In x (flat_map CQ.item_binders b) -> lookup r x <> None).
Proof.
  induction b as [|i b IH]; intros Hb rho r Hk; cbn [CQ.kleisli flat_map] in *.
  - subst. split; [auto|intros x []].
  - inversion Hb as [|? ? Hi Hb']; subst. destruct Hk as [m [Hm Hk]].
    destruct (Hi rho m Hm) as [M1 B1]. destruct (IH Hb' m r Hk) as [M2 B2]. split; [auto|].
    intros x Hx. apply in_app_or in Hx as [Hx|Hx]; [apply M2; apply B1; exact Hx|exact (B2 x Hx)].
Qed.

Lemma item_binds i : binds_ok i.
Proof.
  induction i as [R args|R args|e|c|e|x e|x e|k bs IH] using CQ.item_ind'; unfold binds_ok;
    intros rho r Hi; cbn [CQ.item_den CQ.item_binders] in *.
  - destruct Hi as [ts [_ [t [_ Hd]]]]. exact (atom_binds args t rho r Hd).
  - destruct Hi as [_ [_ [-> _]]]. split; [auto|intros x []].
  - destruct Hi as [-> _]. split; [auto|intros x []].
  - destruct Hi as [-> _]. split; [auto|intros x []].
  - destruct Hi as [-> _]. split; [auto|intros x []].
  - destruct Hi as [v [_ ->]]. split.
    + intros y Hy. rewrite NF.lookup_update. destruct (String.eqb y x); [discriminate|exact Hy].
    + intros y [<-|[]]. rewrite NF.lookup_update, String.eqb_refl. discriminate.
  - destruct Hi as [vs [v [_ [_ ->]]]]. split.
    + intros y Hy. rewrite NF.lookup_update. destruct (String.eqb y x); [discriminate|exact Hy].
    + intros y [<-|[]]. rewrite NF.lookup_update, String.eqb_refl. discriminate.
  - assert (Hb : forall b r', In b bs -> CQ.kleisli (CQ.item_den H db h) b rho r' ->
               (forall x, lookup rho x <> None -> lookup r' x <> None) /\
               (forall x, In x (flat_map CQ.item_binders b) -> lookup r' x <> None)).
    { intros b r' Hin Hk. rewrite Forall_forall in IH. exact (kleisli_binds b (IH b Hin) rho r' Hk). }
    assert (Hr : exists r', (exists b, In b bs /\ CQ.kleisli (CQ.item_den H db h) b rho r') /\
                            r = restrict r' (CQ.block_keep rho bs)).
    { destruct k; destruct Hi as [r' [Hb' ->]]; exists r'; split; auto.
      - apply any_P_iff in Hb'. exact Hb'.
      - exact (first_P_mem _ _ _ Hb'). }
    destruct Hr as [r' [[b [Hin Hk]] ->]]. destruct (Hb b r' Hin Hk) as [M B]. split.
    + intros x Hx. rewrite NF.lookup_restrict. unfold CQ.block_keep. rewrite mem_app.
      assert (Hd : mem x (dom rho) = true) by (apply mem_In, NF.lookup_in_dom; exact Hx).
      rewrite Hd. simpl. apply M. exact Hx.
    + intros x Hx. rewrite NF.lookup_restrict. unfold CQ.block_keep. rewrite mem_app.
      assert (Hc : mem x (CQ.common (map (flat_map CQ.item_binders) bs)) = true) by (apply mem_In; exact Hx).
      rewrite Hc, orb_true_r. apply B. apply (common_mem x _ _ Hx). apply in_map. exact Hin.
Qed.

Lemma body_binds b (rho r : row V) : CQ.kleisli (CQ.item_den H db h) b rho r ->
  forall x, In x (flat_map CQ.item_binders b) -> lookup r x <> None.
Proof.
  intros Hk. apply (proj2 (kleisli_binds b (proj2 (Forall_forall _ _) (fun i _ => item_binds i)) rho r Hk)).
Qed.

End Binds.

(** *** Captures *)

Section Caps.
Context {V Rust : Type} (H : Host V Rust).
Hypothesis Hfvp : FreeVariablePreservation H.

Lemma caps_lets_only (D : list string) cs : forall (h h' : row V) g,
  (forall c, In c cs -> exists k e, c = CapLet k e /\ In k D) -> captures_eval H h cs = Some (h', g) ->
  g = true /\ forall x, ~ In x D -> lookup h' x = lookup h x.
Proof.
  induction cs as [|c cs IH]; intros h h' g Hc E; cbn [captures_eval] in E.
  - inversion E; subst. auto.
  - destruct (Hc c (or_introl eq_refl)) as [k [e [-> Hk]]]. apply bind_some in E as [v [Ev E]].
    destruct (IH _ _ _ (fun c' Hc' => Hc c' (or_intror Hc')) E) as [G Hl]. split; [exact G|].
    intros x Hx. rewrite (Hl x Hx). rewrite NF.lookup_update.
    destruct (String.eqb x k) eqn:Ex; [apply String.eqb_eq in Ex; subst; contradiction|reflexivity].
Qed.

Lemma caps_agree (D : list string) cs : forall (ha hb ha' : row V) g,
  (forall x, ~ In x D -> lookup ha x = lookup hb x) ->
  disjointb (flat_map (fun c => rust_fv H (cap_expr c)) cs) D = true ->
  captures_eval H ha cs = Some (ha', g) ->
  exists hb', captures_eval H hb cs = Some (hb', g) /\ forall x, ~ In x D -> lookup ha' x = lookup hb' x.
Proof.
  induction cs as [|c cs IH]; intros ha hb ha' g Hab Hd E; cbn [captures_eval] in *.
  - inversion E; subst. exists hb. auto.
  - cbn [flat_map] in Hd. unfold disjointb in Hd. rewrite forallb_app in Hd. apply andb_true_iff in Hd as [Hd1 Hd2].
    assert (A : agree_on (rust_fv H (cap_expr c)) (lookup ha) (lookup hb)).
    { intros x Hx. apply Hab. apply mem_false. rewrite forallb_forall in Hd1.
      specialize (Hd1 x Hx). destruct (mem x D); [discriminate|reflexivity]. }
    destruct (Hfvp _ _ _ A) as [Ev [Et _]].
    destruct c as [x e|e]; cbn [cap_expr] in Ev, Et.
    + apply bind_some in E as [v [Ea E]]. rewrite Ev in Ea.
      destruct (IH (update ha x v) (update hb x v) ha' g) as [hb' [Eb Hb']]; auto.
      * intros y Hy. rewrite !NF.lookup_update. destruct (String.eqb y x); auto.
      * exists hb'. rewrite Ea. simpl. auto.
    + apply bind_some in E as [b [Ea E]]. apply bind_some in E as [[h2 g2] [E2 E]]. simpl in E.
      injection E as <- <-.
      destruct (IH ha hb h2 g2 Hab Hd2 E2) as [hb' [Eb Hb']]. exists hb'. rewrite <- Et, Ea. simpl. rewrite Eb. auto.
Qed.

End Caps.

(** *** The theorem *)

Section Main.
Context {V Rust : Type} (H : Host V Rust) (rvar : string -> Rust)
        (rdom : string -> string -> dfun -> Rust -> Rust) (rlit : V -> option Rust) (C : codec V).
Hypothesis Hfvp : FreeVariablePreservation H.
Hypothesis Hrvar : forall x s, rust_value H (rvar x) s = s x.
Hypothesis HC : codec_laws H C.

Lemma output_sim dv (D : list string) (h0 h1 rho sigma : row V) hd :
  (forall x, ~ In x D -> lookup h1 x = lookup h0 x) ->
  encr C dv rho sigma -> disjointb hd D = true ->
  (forall x, In x hd -> isdom dv x = true -> lookup rho x <> None) ->
  (forall t, output h1 hd sigma = Some t -> exists t', output h0 hd rho = Some t' /\ enct C (map dv hd) t' t) /\
  (forall t', output h0 hd rho = Some t' -> exists t, output h1 hd sigma = Some t /\ enct C (map dv hd) t' t).
Proof.
  intros Hh Er. unfold output. induction hd as [|x hd IH]; intros Hd Hb; cbn [mapM].
  - split; intros t E; inversion E; subst; eexists; split; try reflexivity; exact Logic.I.
  - cbn [disjointb forallb] in Hd. unfold disjointb in IH. apply andb_true_iff in Hd as [Hx Hd].
    apply negb_true_iff, mem_false in Hx.
    destruct (IH Hd (fun y Hy => Hb y (or_intror Hy))) as [IH1 IH2].
    assert (P : forall b, match lookup sigma x with Some v => Some v | None => lookup h1 x end = Some b <->
                exists a, match lookup rho x with Some v => Some v | None => lookup h0 x end = Some a /\ encv C (dv x) a b).
    { intros b. specialize (Er x). destruct (lookup rho x) as [a|] eqn:Ea, (lookup sigma x) as [b'|] eqn:Eb;
        try contradiction.
      - split; [intros E; inversion E; subst; exists a; auto|intros [a' [E V']]; inversion E; subst; f_equal;
                exact (encv_fun C _ _ _ _ Er V')].
      - assert (Nx : dv x = None).
        { destruct (dv x) eqn:Dx; [|reflexivity]. exfalso. apply (Hb x (or_introl eq_refl)); [unfold isdom; rewrite Dx; reflexivity|exact Ea]. }
        rewrite Nx, (Hh x Hx). cbn [encv]. split; [intros E; exists b; auto|intros [a' [E ->]]; exact E]. }
    split.
    + intros t E. apply bind_some in E as [b [Eb E]]. apply bind_some in E as [bs [Ebs E]]. inversion E; subst.
      destruct (proj1 (P b) Eb) as [a [Ea Va]]. destruct (IH1 bs Ebs) as [as' [Eas Vas]].
      exists (a :: as'). rewrite Ea, Eas. split; [reflexivity|]. cbn [enct map List.hd tl]. auto.
    + intros t' E. apply bind_some in E as [a [Ea E]]. apply bind_some in E as [as' [Eas E]]. inversion E; subst.
      destruct (IH2 as' Eas) as [bs [Ebs Vbs]].
      assert (Hb' : exists b, match lookup sigma x with Some v => Some v | None => lookup h1 x end = Some b /\ encv C (dv x) a b).
      { specialize (Er x). destruct (lookup rho x) as [a0|] eqn:Ea0, (lookup sigma x) as [b0|] eqn:Eb0; try contradiction.
        - inversion Ea; subst. exists b0. auto.
        - assert (Nx : dv x = None).
          { destruct (dv x) eqn:Dx; [|reflexivity]. exfalso. apply (Hb x (or_introl eq_refl)); [unfold isdom; rewrite Dx; reflexivity|exact Ea0]. }
          rewrite Nx, (Hh x Hx). exists a. split; [|reflexivity]. rewrite ?Ea0 in Ea. exact Ea. }
      destruct Hb' as [b [Eb Vb]]. exists (b :: bs). rewrite Eb, Ebs. split; [reflexivity|]. cbn [enct map List.hd tl]. auto.
Qed.

Lemma nmap_dcaps (dcs : list (dcap (V:=V) (Rust:=Rust))) caps :
  nmap (dcap_capture rdom rlit) dcs = NOk caps ->
  forall c, In c caps -> exists k e, c = CapLet k e /\ In k (map dcap_name dcs).
Proof.
  revert caps. induction dcs as [|[[[k d] f] t] dcs IH]; intros caps E c Hc; cbn [nmap] in E.
  - inversion E; subst. destruct Hc.
  - nbn E c0 E0. nbn E cs E1. inversion E; subst. destruct Hc as [<-|Hc].
    + unfold dcap_capture in E0. nbn E0 e Ee. inversion E0; subst. exists k, (rdom k d f e). split; [reflexivity|left; reflexivity].
    + destruct (IH cs E1 c Hc) as [k' [e [-> Hk]]]. exists k', e. split; [reflexivity|right; exact Hk].
Qed.

Lemma tavoid_closed (D : list string) (h0 h1 : row V) (t : term V Rust) :
  (forall x, ~ In x D -> lookup h1 x = lookup h0 x) -> tavoid H D t = true ->
  term_value H h1 [] t = term_value H h0 [] t.
Proof.
  intros Hh Ha. destruct t as [x|v|e]; cbn [term_value tavoid] in *; try reflexivity.
  assert (A : agree_on (rust_fv H e) (lookup h1) (lookup h0)).
  { intros x Hx. apply Hh. exact (proj1 (disjointb_spec _ _) Ha x Hx). }
  exact (proj1 (Hfvp e _ _ A)).
Qed.

(** [adom_sound]: if A-Domain translates [q0] into [q1] with output
    domains [od], then on every stored database [S] that encodes a logical
    database [L] ([stored]) and every run whose host-once captures evaluate
    with the codes of the codec [C], the answers of [q1] over [S] are exactly
    the encodings of the answers of [q0] over [L]. *)
Theorem adom_sound dm N0 m n q0 q1 od dcs :
  adom H rvar rdom rlit dm N0 m n q0 = NOk (q1, od, dcs) ->
  CQ.decls q1 = CQ.decls q0 /\
  forall L S, stored C dm (CQ.decls q0) L S ->
  forall params h1 g, captures_eval H params (CQ.captures (CQ.query_of q1)) = Some (h1, g) ->
  (forall k d f t, In (k, d, f, t) dcs ->
     exists v c, term_value H h1 [] t = Some v /\ c_code C d f v = Some c /\ lookup h1 k = Some c) ->
  forall t, CQ.answers_den H S q1 params t <-> exists t', CQ.answers_den H L q0 params t' /\ enct C od t' t.
Proof.
  unfold adom. intros E. nbn E r Er. destruct r as [body' st]. cbv beta iota in E.
  nbn E dcaps Ed. nbn E u1 G1. nbn E u2 G2. apply nguard_ok, andb_true_iff in G2 as [G2 G2'].
  nbn E u3 G3. apply nguard_ok in G3. rewrite !andb_true_iff in G3. destruct G3 as [[G3a G3b] G3c].
  nbn E u4 G4. apply nguard_ok in G4. inversion E; subst q1 od dcs. clear E.
  destruct q0 as [decls [hd body caps]]. cbn [CQ.decls CQ.query_of CQ.head CQ.body CQ.captures] in *.
  split; [reflexivity|].
  set (cols := cols_dom dm) in *. set (dv := var_dom (flat_map (item_vdoms cols) body)) in *.
  set (D := map dcap_name (ds_caps st)) in *.
  intros L S Hst params h1 g Ecap Hdc t.
  (* the captures of [q0] *)
  rewrite captures_eval_app in Ecap.
  destruct (captures_eval H params (firstn n caps)) as [[hp gp]|] eqn:Ep; [|discriminate].
  rewrite captures_eval_app in Ecap.
  destruct (captures_eval H hp dcaps) as [[hd' gd]|] eqn:Edc; [|discriminate].
  destruct (captures_eval H hd' (skipn n caps)) as [[h1' g2]|] eqn:Epost; [|discriminate].
  injection Ecap as Eh1 Eg0. subst h1'.
  destruct (caps_lets_only H D dcaps hp hd' gd (nmap_dcaps _ _ Ed) Edc) as [-> Hdp].
  destruct (caps_agree H Hfvp D (skipn n caps) hd' hp h1 g2 Hdp G3b Epost) as [h0 [E0 Hh]].
  assert (Hh' : forall x, ~ In x D -> lookup h1 x = lookup h0 x) by exact Hh.
  assert (Ecap0 : captures_eval H params caps = Some (h0, gp && g2)).
  { rewrite <- (firstn_skipn n caps), captures_eval_app, Ep, E0. reflexivity. }
  (* the simulation's hypotheses *)
  assert (HstR : forall R, In R (map fst decls) ->
    exists tsL tsS, assoc L R = Some tsL /\ assoc S R = Some tsS /\
      (forall u, In u tsS -> exists u', In u' tsL /\ enct C (cols R) u' u) /\
      (forall u', In u' tsL -> exists u, In u tsS /\ enct C (cols R) u' u)) by exact Hst.
  assert (Hcaps : forall k d f t0, In (k, d, f, t0) (ds_caps st) ->
            exists v c, term_value H h0 [] t0 = Some v /\ c_code C d f v = Some c /\ lookup h1 k = Some c).
  { intros k d f t0 Hin. destruct (Hdc k d f t0 Hin) as [v [c [Ev [Ec Ek]]]]. exists v, c.
    rewrite <- (tavoid_closed D h0 h1 t0 Hh'); auto.
    rewrite forallb_forall in G2'. exact (G2' _ Hin). }
  assert (Hbody := tr_body_sound H rvar C dv cols (map fst decls) N0 L S h0 h1 D (ds_caps st) body
                     (proj2 (Forall_forall _ _) (fun i _ => tr_item_sound H rvar C dv cols (map fst decls) N0 L S h0 h1 D (ds_caps st) Hfvp Hrvar HC HstR Hh' Hcaps i))
                     (DSt [] m) st body' Er (incl_refl _) G2).
  destruct Hbody as [_ Hsim]. destruct (Hsim [] [] (encr_nil C dv)) as [Sim1 Sim2].
  assert (Bound : forall rho, CQ.kleisli (CQ.item_den H L h0) body [] rho ->
                  forall x, In x hd -> isdom dv x = true -> lookup rho x <> None).
  { intros rho Hk x Hx Hdx. rewrite forallb_forall in G4. specialize (G4 x Hx).
    rewrite Hdx in G4. simpl in G4. apply mem_In in G4. exact (body_binds H L h0 body [] rho Hk x G4). }
  unfold CQ.answers_den, CQ.body_den. cbn [CQ.captures CQ.query_of CQ.head CQ.body]. split.
  - intros [h [Eh [sigma [Hk Ho]]]].
    rewrite captures_eval_app, Ep, captures_eval_app, Edc, Epost in Eh. simpl in Eh. injection Eh as <- Eg.
    destruct (Sim1 sigma Hk) as [rho [Hk0 Er0]].
    destruct (proj1 (output_sim dv D h0 h1 rho sigma hd Hh' Er0 G3a (Bound rho Hk0)) t Ho) as [t' [Ho' Et]].
    exists t'. split; [|exact Et]. exists h0. split; [rewrite Ecap0, Eg; reflexivity|]. exists rho. auto.
  - intros [t' [[h [Eh [rho [Hk Ho]]]] Et]]. rewrite Ecap0 in Eh. injection Eh as <- Eg.
    destruct (Sim2 rho Hk) as [sigma [Hk1 Er0]].
    destruct (proj2 (output_sim dv D h0 h1 rho sigma hd Hh' Er0 G3a (Bound rho Hk)) t' Ho) as [t'' [Ho' Et']].
    rewrite (enct_fun C _ _ _ _ Et Et') in *. exists h1. split.
    + rewrite captures_eval_app, Ep, captures_eval_app, Edc, Epost. simpl. rewrite Eg. reflexivity.
    + exists sigma. auto.
Qed.

(** The captures of the translated program evaluate exactly when those of
    the source do, with the same gate. *)
Lemma adom_captures dm N0 m n q0 q1 od dcs :
  adom H rvar rdom rlit dm N0 m n q0 = NOk (q1, od, dcs) ->
  forall params h1 g, captures_eval H params (CQ.captures (CQ.query_of q1)) = Some (h1, g) ->
  exists h0, captures_eval H params (CQ.captures (CQ.query_of q0)) = Some (h0, g).
Proof.
  unfold adom. intros E. nbn E r Er. destruct r as [body' st]. cbv beta iota in E.
  nbn E dcaps Ed. nbn E u1 G1. nbn E u2 G2. nbn E u3 G3. apply nguard_ok in G3.
  rewrite !andb_true_iff in G3. destruct G3 as [[G3a G3b] G3c].
  nbn E u4 G4. inversion E; subst q1 od dcs. clear E.
  destruct q0 as [decls [hd body caps]]. cbn [CQ.decls CQ.query_of CQ.head CQ.body CQ.captures] in *.
  intros params h1 g Ecap.
  rewrite captures_eval_app in Ecap.
  destruct (captures_eval H params (firstn n caps)) as [[hp gp]|] eqn:Ep; [|discriminate].
  rewrite captures_eval_app in Ecap.
  destruct (captures_eval H hp dcaps) as [[hd' gd]|] eqn:Edc; [|discriminate].
  destruct (captures_eval H hd' (skipn n caps)) as [[h1' g2]|] eqn:Epost; [|discriminate].
  injection Ecap as Eh1 Eg0. subst h1' g.
  destruct (caps_lets_only H _ dcaps hp hd' gd (nmap_dcaps _ _ Ed) Edc) as [-> Hdp].
  destruct (caps_agree H Hfvp _ (skipn n caps) hd' hp h1 g2 Hdp G3b Epost) as [h0 [E0 _]].
  exists h0. rewrite <- (firstn_skipn n caps), captures_eval_app, Ep, E0. reflexivity.
Qed.

(** Each generated capture [(k, d, f, t)] is the capture
    [k = rdom k d f e] of the translated program, [e] the Rust spelling of
    [t]; the generated names are distinct and outside the source's
    capture binders after the first [n]. *)
Lemma adom_dcaps dm N0 m n q0 q1 od dcs :
  adom H rvar rdom rlit dm N0 m n q0 = NOk (q1, od, dcs) ->
  forall k d f t, In (k, d, f, t) dcs ->
    exists e, operand_payload rlit t = NOk e /\ In (CapLet k (rdom k d f e)) (CQ.captures (CQ.query_of q1)).
Proof.
  unfold adom. intros E. nbn E r Er. destruct r as [body' st]. cbv beta iota in E.
  nbn E dcaps Ed. nbn E u1 G1. nbn E u2 G2. nbn E u3 G3. nbn E u4 G4. inversion E; subst q1 od dcs. clear E.
  cbn [CQ.captures CQ.query_of]. intros k d f t Hin.
  assert (Hd : exists e, operand_payload rlit t = NOk e /\ In (CapLet k (rdom k d f e)) dcaps).
  { clear -Ed Hin. revert dcaps Ed Hin. generalize (ds_caps st) as l.
    induction l as [|c l IH]; intros dcaps E Hin; [destruct Hin|]. cbn [nmap] in E.
    nbn E c0 E0. nbn E cs E1. inversion E; subst. destruct Hin as [->|Hin].
    - unfold dcap_capture in E0. nbn E0 e Ee. inversion E0; subst. exists e. split; [exact Ee|left; reflexivity].
    - destruct (IH cs E1 Hin) as [e [Ee He]]. exists e. split; [exact Ee|right; exact He]. }
  destruct Hd as [e [Ee He]]. exists e. split; [exact Ee|]. apply in_or_app. right. apply in_or_app. left. exact He.
Qed.

End Main.
