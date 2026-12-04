(** * Sequence: syntax and meaning of the graded Sequence program

    Syntax mirrors [cq_lang_sequence::Term] ([languages/cq-lang-sequence/src/lib.rs:161-193]):

    | Rocq                    | Rust / printed                                  |
    |-------------------------|-------------------------------------------------|
    | [SRows r]               | [Rows] [rows r]                                 |
    | [SRef x]                | [Ref] [x] (an earlier definition)               |
    | [SMap r t]              | [Map] [map r t]                                 |
    | [SCompact r t]          | [Compact] [compact r t]                         |
    | [SFlatten t]            | [Flatten] [flatten t]                           |
    | [SLookup b K t]         | [Lookup] [lookup b [K] t]                       |
    | [STile n t]             | [Tile] [tile n [items m] t] (sizes not meaning) |
    | [SPartition K p t]      | [PartitionK] [partition_k [K](p) t]             |
    | [SFold m t]             | [Fold] [fold count|or|sum c t]                  |
    | [SGroup r t]            | [Group] [group r t]                             |
    | [SCanon t]              | [Canon] [canon t]                               |
    | [SStore t]              | [Store] [store [capacity n] t]                  |
    | [SChoose ts]            | [Choose] [choose [g => t, ..]] (guards dropped) |
    | [SUnion ts]             | [Union] [union [t, ..]]                         |

    The graded program's [graded], [evidence], [representation] and output
    protocol are not meaning (backend_ir.tex:420-423, "changes no value").

    ** Meaning

    Sequence computes in Seq; its result's image in Bag and Set must equal the
    front-end value (backend_ir.tex:40-55).  A term here denotes the possible
    *streams* (lists of rows: the positions after alpha forgets partition
    levels) that a realization may produce, as a relation [run t l].  Its
    support is a set; its multiplicity is what duplicate-freeness (D1) is
    about.  The rules are the tex's equations, one per constructor:

    - [rows r]: the retained or host rows of Physical result [r]; a host
      rename's scan enumerates the stored tuples once each, renamed
      (PH-UniqueInput, ir_physical.tex:334-342); [unit] has one row.
    - [map r t] / [compact r t]: the row path of Physical operators from
      [t]'s result to [r] (backend_ir.tex "Map and compact" :141-218): the
      Kleisli composite of the row functions [rowfn], each realized by a
      list whose support is the row function's set, of length at most one for
      every operator but a generator bind (BE-Alpha).  A semi or anti step
      on a path is a membership filter against the Physical result [b] of
      its right operand, the provider read the checker records
      (backend_ir.tex "Map and compact": the right operand "is closed over
      through the provider read ..., not streamed"); a semi's realization
      tests its key, which is the common heading (PH-H-Keys; the validator
      checks it on every path step).
    - [compact r (lookup b [K] t)]: membership filtering by provider [b] on
      [K], polarity of the Physical semi/anti/membership probe [r].  A
      provider's build stream ([build_run]) is the stream of the earlier
      Sequence definition named [b] if there is one, else [rows b].
    - [flatten (lookup b [K] t)]: BE-Bind: each row merged with every row of
      the provider's build stream that agrees with it on [K].
    - [union [ts]]: concatenation.  [group r t]: the realization folds the
      input stream (not a set): one row per distinct key of the stream
      ([gstream]); it equals RA-Group only when the stream is distinct.
    - [canon t] (BE-CanonUnique, backend_ir.tex:267-272, 357-374): a
      complete distinct-row build where the canonical reference executes one
      (a [host] reference, or a [rows] record of a [let] result) on a flat
      stream; elsewhere the stream passes through or is deduplicated (a
      realization may do either: the model makes no claim).
    - [store t]: the same stream; a [store (canon t)] may publish a distinct
      record (BE-CanonPublished, :274-278) -- again no claim either way.
    - [tile], [partition_k]: a reordering of the stream; [flatten] of such a
      level: the same stream (BE-Offsets).  A [canon] over a [partition_k]
      of a flat stream deduplicates each part, hence the whole stream
      (BE-KeyPartCanon), where the canonical reference executes.  [choose]: any arm
      (BE-Choose).  [fold] and an unflattened [lookup] have no meaning here
      (D2: fold is outside the certified fragment).

    [seq_answers]: the printed answer list is the head projection of a run
    of the final definition, deduplicated when Physical records a head
    dedup (PH-HeadDedup), and empty when an [if] capture is false.

    Trusted (the printers' realization): a printer's emitted answer list is
    one of these.  That is the T-Pull obligation (backend_ir.tex:975-991,
    "supp alpha(run_M t) = [[s]]") made per constructor, together with the
    provider law "lookups enumerate exactly the matching items of the
    build" (ir_structures.tex:736-740) and the printers' canon placement of
    backend_ir.tex:357-374. *)

From Stdlib Require Import List String Bool Permutation.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group.
From MiniLinq Require RA Physical.

Local Open Scope string_scope.

Inductive monoid : Type := MCount | MOr | MSum (column : string).

Inductive sterm : Type :=
| SRows (r : string)
| SRef (x : string)
| SMap (r : string) (t : sterm)
| SCompact (r : string) (t : sterm)
| SFlatten (t : sterm)
| SLookup (b : string) (keys : list string) (t : sterm)
| STile (n : nat) (t : sterm)
| SPartition (keys : list string) (parts : nat) (t : sterm)
| SFold (m : monoid) (t : sterm)
| SGroup (r : string) (t : sterm)
| SCanon (t : sterm)
| SStore (t : sterm)
| SChoose (arms : list sterm)
| SUnion (arms : list sterm).

(** A nested induction principle (arms of [choose] and [union]). *)
Section STermInd.
Variable P : sterm -> Prop.
Hypothesis HRows : forall r, P (SRows r).
Hypothesis HRef : forall x, P (SRef x).
Hypothesis HMap : forall r t, P t -> P (SMap r t).
Hypothesis HCompact : forall r t, P t -> P (SCompact r t).
Hypothesis HFlatten : forall t, P t -> P (SFlatten t).
Hypothesis HLookup : forall b k t, P t -> P (SLookup b k t).
Hypothesis HTile : forall n t, P t -> P (STile n t).
Hypothesis HPartition : forall k p t, P t -> P (SPartition k p t).
Hypothesis HFold : forall m t, P t -> P (SFold m t).
Hypothesis HGroup : forall r t, P t -> P (SGroup r t).
Hypothesis HCanon : forall t, P t -> P (SCanon t).
Hypothesis HStore : forall t, P t -> P (SStore t).
Hypothesis HChoose : forall ts, Forall P ts -> P (SChoose ts).
Hypothesis HUnion : forall ts, Forall P ts -> P (SUnion ts).

Fixpoint sterm_ind' (t : sterm) : P t :=
  match t with
  | SRows r => HRows r
  | SRef x => HRef x
  | SMap r t => HMap r t (sterm_ind' t)
  | SCompact r t => HCompact r t (sterm_ind' t)
  | SFlatten t => HFlatten t (sterm_ind' t)
  | SLookup b k t => HLookup b k t (sterm_ind' t)
  | STile n t => HTile n t (sterm_ind' t)
  | SPartition k p t => HPartition k p t (sterm_ind' t)
  | SFold m t => HFold m t (sterm_ind' t)
  | SGroup r t => HGroup r t (sterm_ind' t)
  | SCanon t => HCanon t (sterm_ind' t)
  | SStore t => HStore t (sterm_ind' t)
  | SChoose ts => HChoose ts ((fix go (l : list sterm) : Forall P l := match l with [] => Forall_nil P | a :: l' => Forall_cons a (sterm_ind' a) (go l') end) ts)
  | SUnion ts => HUnion ts ((fix go (l : list sterm) : Forall P l := match l with [] => Forall_nil P | a :: l' => Forall_cons a (sterm_ind' a) (go l') end) ts)
  end.
End STermInd.

Record sprogram : Type := SProgram { sq_defs : list (string * sterm) }.

(** The canonical references Structures records ([r canon = rows | host |
    [K]], [cq_lang_structures::CanonSource]). *)
Inductive canon_ref : Type := CanonRows | CanonHost | CanonKeys.

Definition sfacts : Type := list (string * canon_ref).

Section Sequence.
Context {V Rust : Type} (H : Host V Rust) (db : database V).
Context (P : Physical.program V Rust) (F : sfacts).

Notation row := (row V).

(** ** Physical results *)

Definition pdef (r : string) : option (Physical.definition V Rust) :=
  find (fun d => String.eqb (Physical.d_name d) r) (Physical.ph_defs P).

Definition pop (r : string) : option (Physical.operator V Rust) := option_map Physical.d_op (pdef r).

Definition pmode (r : string) : option Physical.mode := option_map Physical.d_mode (pdef r).

(** The operators a [map]/[compact] row path may cross: one input row each
    (select, point, range, guard, bind, project, and a semi or anti, whose
    right operand is read through its provider, not streamed). *)
Definition path_input (op : Physical.operator V Rust) : option string :=
  match op with
  | Physical.PSelect _ s _ _ | Physical.PGuard s _ _ | Physical.PBind s _ _ _ _
  | Physical.PProject s _ | Physical.PSemi _ _ s _ | Physical.PAnti _ _ s _ => Some s
  | _ => None
  end.

(** The row path [r1 .. rk] from [s0] (exclusive) to [r]: [rk = r],
    [r(i) = in(r(i+1))], [in(r1) = s0] (backend_ir.tex:166-171). *)
Fixpoint path_to (fuel : nat) (s0 r : string) : option (list string) :=
  if String.eqb r s0 then Some []
  else match fuel with
       | O => None
       | S f => op <- pop r ;; s <- path_input op ;; p <- path_to f s0 s ;; Some (p ++ [r])%list
       end.

Definition path_ops (s0 r : string) : option (list (RA.operator V Rust)) :=
  p <- path_to (List.length (Physical.ph_defs P)) s0 r ;;
  mapM (fun n => option_map Physical.erase_op (pop n)) p.

Definition same_set (a b : list string) : bool :=
  forallb (fun k => mem k b) a && forallb (fun k => mem k a) b.

(** The Physical probe/merge a [flatten (lookup b [K] t)] reads (BE-Bind). *)
Definition find_join (b : string) (K : list string) (l : string) : option string :=
  option_map Physical.d_name
    (find (fun d => match Physical.d_op d with
                    | Physical.PProbe _ K' l' b' | Physical.PMerge _ K' l' b' =>
                        String.eqb l l' && String.eqb b b' && same_set K K'
                    | _ => false
                    end) (Physical.ph_defs P)).

Fixpoint names_eqb (a b : list string) : bool :=
  match a, b with
  | [], [] => true
  | x :: a', y :: b' => String.eqb x y && names_eqb a' b'
  | _, _ => false
  end.

(** The Physical union whose operands, in order, the arms stand for. *)
Definition find_union (arms : list (option string)) : option string :=
  match mapM (fun o => o) arms with
  | None => None
  | Some os =>
      option_map Physical.d_name
        (find (fun d => match Physical.d_op d with
                        | Physical.PUnion _ _ rs _ => names_eqb rs os
                        | _ => false
                        end) (Physical.ph_defs P))
  end.

(** ** What a term stands for

    [stands D t = (Some r, flat)]: [t] stands for Physical result [r]
    (the erasure [E] of sequence-meaning.md §3.4 / backend_ir.tex "Map and
    compact": "[map r t] and [compact r t] erase to [r]"), and [flat] says
    that no [tile]/[partition_k] level is open.  [D] holds the earlier
    definitions. *)
Definition sinfo : Type := (option string * bool)%type.

Fixpoint stands (D : list (string * sinfo)) (t : sterm) : sinfo :=
  match t with
  | SRows r => (option_map (fun _ => r) (pdef r), true)
  | SRef x => match assoc D x with Some i => i | None => (None, false) end
  | SMap r t0 => let i := stands D t0 in (option_map (fun _ => r) (fst i), snd i)
  | SCompact r t0 =>
      match t0 with
      | SLookup _ _ t1 => let i := stands D t1 in (option_map (fun _ => r) (fst i), snd i)
      | _ => let i := stands D t0 in (option_map (fun _ => r) (fst i), snd i)
      end
  | SFlatten t0 =>
      match t0 with
      | SLookup b K t1 =>
          let i := stands D t1 in
          (match fst i with Some l => find_join b K l | None => None end, snd i)
      | _ =>
          (** BE-Offsets: closing the level a [tile]/[partition_k] (possibly
              under [canon]) opened; any other nesting stays non-flat. *)
          (fst (stands D t0),
           match t0 with
           | STile _ t1 | SPartition _ _ t1 | SCanon (STile _ t1) | SCanon (SPartition _ _ t1) => snd (stands D t1)
           | _ => false
           end)
      end
  | SLookup _ _ _ | SFold _ _ => (None, false)
  | STile _ t0 | SPartition _ _ t0 => (fst (stands D t0), false)
  | SCanon t0 | SStore t0 => stands D t0
  | SGroup r t0 => (option_map (fun _ => r) (fst (stands D t0)), snd (stands D t0))
  | SChoose arms =>
      match arms with
      | [] => (None, false)
      | a :: rest =>
          (fst (stands D a),
           snd (stands D a) && (fix go l := match l with [] => true | b :: l' => snd (stands D b) && go l' end) rest)
      end
  | SUnion arms =>
      (find_union ((fix go l := match l with [] => [] | b :: l' => fst (stands D b) :: go l' end) arms),
       (fix go l := match l with [] => true | b :: l' => snd (stands D b) && go l' end) arms)
  end.

(** BE-CanonUnique: [canon t] executes a complete distinct-row build at the
    constructor when [t] stands for a flat result whose canonical reference
    is [host], or [rows] with mode [let]. *)
Definition executes (D : list (string * sinfo)) (t : sterm) : bool :=
  match t with
  | SPartition _ _ t1 =>
      (** BE-KeyPartCanon (contract.rs:1389-1415): a canon over one key
          partition of a flat stream deduplicates each part; equal rows have
          equal keys and so share a part, and the parts' union is distinct. *)
      match stands D t1 with
      | (Some r, true) =>
          match assoc F r, pmode r with Some CanonRows, Some Physical.Let => true | _, _ => false end
      | _ => false
      end
  | _ =>
      match stands D t with
      | (Some r, true) =>
          match assoc F r with
          | Some CanonHost => true
          | Some CanonRows => match pmode r with Some Physical.Let => true | _ => false end
          | _ => false
          end
      | _ => false
      end
  end.

Definition is_canon (t : sterm) : bool := match t with SCanon _ => true | _ => false end.

Definition head_dedup : bool := Physical.ph_return_canon P || Physical.ph_return_dedup P.

(** ** Streams *)

Context (h : row).

(** The Physical results, in the erasure meaning ([Physical.answers_den]). *)
Definition penv : list (string * (row -> Prop)) :=
  RA.den_defs H db (Physical.ph_decls P) h [] (RA.p_defs (Physical.erase P)).

Definition prel (r : string) : row -> Prop := RA.rel penv r.

(** Two rows are the same valuation when they look up alike ([row_same]);
    a stream has a set of rows as support up to that identity. *)
Definition sup_eq (l : list row) (S : row -> Prop) : Prop :=
  (forall y, In y l -> S y) /\ (forall y, S y -> exists y', In y' l /\ row_same y y').

Definition distinct (l : list row) : Prop := ForallOrdPairs (fun a b => ~ row_same a b) l.

Definition dedup_of (l0 l : list row) : Prop :=
  (forall y, In y l -> In y l0) /\ (forall y, In y l0 -> exists y', In y' l /\ row_same y y') /\ distinct l.

(** The row function of a single-input operator (backend_ir.tex:150-158).
    A semi or anti step keeps its row when the Physical result [b] has
    (lacks) a partner: RA-Semijoin's compatibility, RA-Anti's agreement on
    its columns. *)
Definition rowfn (op : RA.operator V Rust) (x y : row) : Prop :=
  match op with
  | RA.Select _ eqs cs => y = x /\ all_P (equality_den y) eqs /\ all_P (constraint_den H h y) cs
  | RA.Guard _ e _ => y = x /\ rust_test H e (env h y) = Some true
  | RA.Bind _ false z e _ => exists v, rust_value H e (env h x) = Some v /\ y = update x z v
  | RA.Bind _ true z e _ => exists vs v, rust_iter H e (env h x) = Some vs /\ In v vs /\ y = update x z v
  | RA.Project _ keep => y = restrict x keep
  | RA.Semijoin _ b => y = x /\ exists z, prel b z /\ RA.compatible_den x z
  | RA.Anti cols _ b => y = x /\ ~ (exists z, prel b z /\ RA.agree_den cols x z)
  | _ => False
  end.

Definition single_valued (op : RA.operator V Rust) : bool :=
  match op with RA.Bind _ true _ _ _ => false | _ => true end.

(** One realized step: a list with the row function's support, at most one
    row unless the operator is a generator. *)
Definition step (op : RA.operator V Rust) (x : row) (s : list row) : Prop :=
  (forall y, In y s <-> rowfn op x y) /\ (single_valued op = true -> List.length s <= 1).

Fixpoint path_run (ops : list (RA.operator V Rust)) (x : row) (s : list row) : Prop :=
  match ops with
  | [] => s = [x]
  | op :: ops' => exists s1 ss, step op x s1 /\ Forall2 (path_run ops') s1 ss /\ s = List.concat ss
  end.

Definition map_run (ops : list (RA.operator V Rust)) (l0 l : list row) : Prop :=
  exists ss, Forall2 (path_run ops) l0 ss /\ l = List.concat ss.

(** The rows of a retained or host result, and the build stream of a
    provider over it.  A host rename's scan enumerates the stored tuples,
    each once, renamed (the IO set contract, PH-UniqueInput); [unit] is one
    row. *)
Definition rename_scan (R : string) (m : list (string * string)) (C : list (string * term V Rust))
    (l : list row) : Prop :=
  exists cols ts prep ts', assoc (Physical.ph_decls P) R = Some cols /\ assoc db R = Some ts /\
    RA.rename_prep H cols h m C = Some prep /\ Permutation ts' ts /\
    l = flat_map (fun t => if RA.constants_hold H (snd prep) t
                           then match RA.rename_row (fst prep) t with Some x => [x] | None => [] end
                           else []) ts'.

Definition rows_run (r : string) (l : list row) : Prop :=
  sup_eq l (prel r) /\
  (forall R m C, pop r = Some (Physical.PRename R m C) -> rename_scan R m C l) /\
  (pop r = Some Physical.PUnit -> List.length l <= 1).

Definition agreeb (K : list string) (x y : row) : bool := RA.agree H K x y.

(** The realized fold of [group]: one row per distinct key of the stream,
    each aggregate over the stream's rows with that key (multiplicity kept;
    [Group.group_interp] without its deduplication). *)
Definition gstream (a : list row) (keys : list string) (aggs : list aggregate) : option (list row) :=
  ks <- mapM (key_of h keys) a ;;
  let kvs := match keys with [] => [[]] | _ :: _ => dedup (tuple_eqb H) ks end in
  mapM (fun kv =>
          let ms := filter (fun x => match key_of h keys x with Some k => tuple_eqb H kv k | None => false end) a in
          avs <- mapM (agg_row H h ms) aggs ;; Some (combine keys kv ++ combine (map agg_name aggs) avs)%list) kvs.

Definition senv : Type := list (string * (list row -> Prop)).

(** The build stream of a provider over Physical result [b]: the stream of
    the earlier Sequence definition named [b] when there is one (the record
    a [let] result's definition stores; the provider is built over it,
    structures [b = @provider ..]), otherwise the host or retained rows of
    [b]. *)
Definition build_run (Sg : senv) (b : string) (lb : list row) : Prop :=
  match assoc Sg b with Some R => R lb | None => rows_run b lb end.

Fixpoint run (Sg : senv) (D : list (string * sinfo)) (t : sterm) {struct t} : list row -> Prop :=
  match t with
  | SRows r => rows_run r
  | SRef x => fun l => match assoc Sg x with Some R => R l | None => False end
  | SMap r t0 => fun l => exists l0, run Sg D t0 l0 /\
      match fst (stands D t0) with
      | Some s0 => match path_ops s0 r with Some ops => map_run ops l0 l | None => False end
      | None => False
      end
  | SCompact r t0 =>
      match t0 with
      | SLookup b K t1 => fun l => exists l0 lb, run Sg D t1 l0 /\ build_run Sg b lb /\
          match pop r with
          | Some (Physical.PSemi _ _ _ _) | Some (Physical.PProbe _ _ _ _) =>
              l = filter (fun x => existsb (agreeb K x) lb) l0
          | Some (Physical.PAnti _ _ _ _) => l = filter (fun x => negb (existsb (agreeb K x) lb)) l0
          | _ => False
          end
      | _ => fun l => exists l0, run Sg D t0 l0 /\
          match fst (stands D t0) with
          | Some s0 => match path_ops s0 r with Some ops => map_run ops l0 l | None => False end
          | None => False
          end
      end
  | SFlatten t0 =>
      match t0 with
      | SLookup b K t1 => fun l => exists l0 lb, run Sg D t1 l0 /\ build_run Sg b lb /\
          l = flat_map (fun x => map (merge x) (filter (agreeb K x) lb)) l0
      | _ => run Sg D t0
      end
  | SLookup _ _ _ | SFold _ _ => fun _ => False
  | STile _ t0 | SPartition _ _ t0 => fun l => exists l0, run Sg D t0 l0 /\ Permutation l l0
  | SGroup r t0 => fun l => exists l0, run Sg D t0 l0 /\
      match pop r with
      | Some (Physical.PGroup _ keys aggs) => gstream l0 keys aggs = Some l
      | _ => False
      end
  | SCanon t0 => fun l => exists l0, run Sg D t0 l0 /\
      (if executes D t0 then dedup_of l0 l else Permutation l l0 \/ dedup_of l0 l)
  | SStore t0 => fun l => exists l0, run Sg D t0 l0 /\ (l = l0 \/ (is_canon t0 = true /\ dedup_of l0 l))
  | SChoose arms => fun l =>
      (fix any_run (ts : list sterm) : Prop :=
         match ts with [] => False | a :: rest => run Sg D a l \/ any_run rest end) arms
  | SUnion arms =>
      (fix all_run (ts : list sterm) : list row -> Prop :=
         match ts with
         | [] => fun l => l = []
         | a :: rest => fun l => exists l1 l2, run Sg D a l1 /\ all_run rest l2 /\ l = (l1 ++ l2)%list
         end) arms
  end.

(** The definitions in order: each may read the earlier ones. *)
Fixpoint run_defs (Sg : senv) (D : list (string * sinfo)) (ds : list (string * sterm))
  : senv * list (string * sinfo) :=
  match ds with
  | [] => (Sg, D)
  | (n, t) :: ds' => run_defs ((n, run Sg D t) :: Sg) ((n, stands D t) :: D) ds'
  end.

End Sequence.

Definition last_name (Q : sprogram) : option string :=
  match rev (sq_defs Q) with [] => None | (n, _) :: _ => Some n end.

(** The printed answer lists of a Sequence program over its Physical and
    Structures programs: a run of its final definition, projected to the
    head (deduplicated under a recorded head dedup), or nothing when an
    [if] capture is false. *)
Definition seq_answers {V Rust} (H : Host V Rust) (db : database V) (P : Physical.program V Rust)
    (F : sfacts) (Q : sprogram) (params : row V) (ts : list (list V)) : Prop :=
  exists h g, captures_eval H params (Physical.ph_captures P) = Some (h, g) /\
  exists n R l, last_name Q = Some n /\
    assoc (fst (run_defs H db P F h [] [] (sq_defs Q))) n = Some R /\ R l /\
    ((g = false /\ ts = []) \/
     (g = true /\ exists us, mapM (output h (Physical.ph_head P)) l = Some us /\
        ts = if head_dedup P then dedup (tuple_eqb H) us else us)).
