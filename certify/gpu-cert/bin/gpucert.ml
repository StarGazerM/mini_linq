(* gpucert: the run certificate checker (certify/gpu-cert/README.md).

   gpucert validate GRADE
     reads one grade text with the verified reader and runs seq_validate.
     Exit 0 accepted, 1 rejected, 3 out of fragment.

   gpucert check DIR
     checks every stage listed in DIR/certificate.txt with the extracted
     [RunCheck.check_run] and every recorded chain (a stage input that is an
     earlier stage's published answer) with the extracted [answers_same].
     Exit 0 when every stage is accepted and every chain is equal; 1 when one
     is rejected or differs; 3 when a stage is out of the fragment (and none
     is rejected); 2 usage or unreadable input.

   Everything in this file is untrusted except as a reader: it turns the
   certificate files into the extracted checker's arguments (FORMAT below)
   and prints the checker's verdict.

   FORMAT (written by experiments/gpu/tpch/src/certificate.rs):
     certificate.txt  lines "stage NAME" and "chain CONSUMER RELATION PRODUCER [I...]"
                      (I: the producer's nullable columns, read by the consumer
                      as a value lane and a trailing presence flag)
     NAME.grade       the grade text: realization { physical {..} structures {..} sequence {..} }
     NAME.params      lines "HOST-NAME<TAB>VALUE"
     NAME.db          sections "relation NAME COUNT", then COUNT lines of values
     NAME.answers     a line "answers COUNT", then COUNT lines of values
   A value is an integer (decimal, optional '-'), T / F (bool), N (None) or
   S<value> (Some). Values on a line are separated by one space. *)

module C = Gpucertified

exception Bad of string

let read_file path =
  let ic = open_in_bin path in
  Fun.protect ~finally:(fun () -> close_in ic) (fun () -> really_input_string ic (in_channel_length ic))

(* Integers to the extracted binary Z, through Int64 (every stored column and
   answer of the GPU runtime is at most 64 bits wide). Unsigned 64-bit values
   above Int64.max are read digit by digit. *)
let rec pos_of_int64 n =
  if Int64.equal n 1L then C.XH
  else if Int64.equal (Int64.logand n 1L) 1L then C.XI (pos_of_int64 (Int64.shift_right_logical n 1))
  else C.XO (pos_of_int64 (Int64.shift_right_logical n 1))

(* Positive arithmetic for the rare out-of-Int64 literal: p*10 + d. *)
let rec pos_succ = function C.XH -> C.XO C.XH | C.XO p -> C.XI p | C.XI p -> C.XO (pos_succ p)
let rec pos_add a b =
  match a, b with
  | C.XH, p | p, C.XH -> pos_succ p
  | C.XO a, C.XO b -> C.XO (pos_add a b)
  | C.XO a, C.XI b | C.XI a, C.XO b -> C.XI (pos_add a b)
  | C.XI a, C.XI b -> C.XO (pos_succ (pos_add a b))
let pos_mul10 p = let p2 = C.XO p in pos_add (C.XO (C.XO p2)) p2

let z_of_digits neg s =
  let n = String.length s in
  match Int64.of_string_opt (if neg then "-" ^ s else s) with
  | Some 0L -> C.Z0
  | Some v when Int64.compare v 0L > 0 -> C.Zpos (pos_of_int64 v)
  | Some v when not (Int64.equal v Int64.min_int) -> C.Zneg (pos_of_int64 (Int64.neg v))
  | _ ->
      let p = ref None in
      for i = 0 to n - 1 do
        let d = Char.code s.[i] - 48 in
        if d < 0 || d > 9 then raise (Bad ("integer " ^ s));
        let base = match !p with None -> None | Some q -> Some (pos_mul10 q) in
        p := (match base, d with
              | None, 0 -> None
              | None, d -> Some (pos_of_int64 (Int64.of_int d))
              | Some q, 0 -> Some q
              | Some q, d -> Some (pos_add q (pos_of_int64 (Int64.of_int d))))
      done;
      (match !p with None -> C.Z0 | Some q -> if neg then C.Zneg q else C.Zpos q)

(* Equal tokens share one value: the Rocq representation of an integer is a
   tree, and sharing keeps large relations within memory. *)
let interned : (string, C.value) Hashtbl.t = Hashtbl.create 1_000_003

let rec value_of tok =
  match Hashtbl.find_opt interned tok with
  | Some v -> v
  | None ->
      let v =
        match tok with
        | "" -> raise (Bad "empty value")
        | "T" -> C.VBool true
        | "F" -> C.VBool false
        | "N" -> C.VNone
        | _ when tok.[0] = 'S' -> C.VSome (value_of (String.sub tok 1 (String.length tok - 1)))
        | _ when tok.[0] = '-' -> C.VInt (z_of_digits true (String.sub tok 1 (String.length tok - 1)))
        | _ -> C.VInt (z_of_digits false tok)
      in
      Hashtbl.add interned tok v;
      v

let tuple_of_line line =
  if line = "" then [] else List.map value_of (String.split_on_char ' ' line)

let with_lines path f =
  let ic = open_in_bin path in
  Fun.protect ~finally:(fun () -> close_in ic) (fun () -> f ic)

let read_rows ic count =
  let rec go n acc = if n = 0 then List.rev acc else go (n - 1) (tuple_of_line (input_line ic) :: acc) in
  go count []

let header ic keyword =
  match String.split_on_char ' ' (input_line ic) with
  | [ k; name; count ] when k = keyword && keyword = "relation" -> (name, int_of_string count)
  | [ k; count ] when k = keyword -> ("", int_of_string count)
  | _ -> raise (Bad ("expected a " ^ keyword ^ " header"))

let read_db path : C.value C.database =
  with_lines path (fun ic ->
      let rec go acc =
        match header ic "relation" with
        | exception End_of_file -> List.rev acc
        | name, count -> go ((name, read_rows ic count) :: acc)
      in
      go [])

let read_answers path =
  with_lines path (fun ic -> let _, count = header ic "answers" in read_rows ic count)

let read_params path : C.value C.row =
  with_lines path (fun ic ->
      let rec go acc =
        match input_line ic with
        | exception End_of_file -> List.rev acc
        | "" -> go acc
        | line -> (
            match String.index_opt line '\t' with
            | Some i ->
                go ((String.sub line 0 i, value_of (String.sub line (i + 1) (String.length line - i - 1))) :: acc)
            | None -> raise (Bad ("parameter line " ^ line)))
      in
      go [])


let now () = Unix.gettimeofday ()

type verdict = Accepted | Rejected of string | Out of string

let check_stage dir name =
  let file ext = Filename.concat dir (name ^ ext) in
  let t0 = now () in
  let gr = read_file (file ".grade") in
  let params = read_params (file ".params") in
  let db = read_db (file ".db") in
  let printed = read_answers (file ".answers") in
  let t1 = now () in
  let verdict =
    match C.check_run gr db params printed with
    | C.Inr m -> Out m
    | C.Inl None -> Accepted
    | C.Inl (Some m) -> Rejected m
  in
  let t2 = now () in
  let rows = List.fold_left (fun n (_, ts) -> n + List.length ts) 0 db in
  Printf.printf "stage %s: %s; stored rows %d; printed %d; read %.2fs; check %.2fs\n%!" name
    (match verdict with
     | Accepted -> "accepted"
     | Rejected m -> "rejected: " ^ m
     | Out m -> "out of fragment: " ^ m)
    rows (List.length printed) (t1 -. t0) (t2 -. t1);
  (verdict, db, printed)

(* A consumer reads each nullable column [i] of [presence] as a value lane
   at [i] and a presence flag after the logical columns (experiments/gpu/
   tpch/src/nullable.rs [pack]); restore the producer's [Option] value. *)
let unpack presence row =
  if presence = [] then row
  else begin
    let width = List.length row - List.length presence in
    let cells = Array.of_list row in
    let logical = Array.sub cells 0 width in
    List.iteri
      (fun j i ->
        logical.(i) <-
          (match cells.(width + j) with
           | C.VBool true -> C.VSome cells.(i)
           | C.VBool false -> C.VNone
           | _ -> raise (Bad "presence lane is not a bool")))
      presence;
    Array.to_list logical
  end

let check dir =
  let lines =
    String.split_on_char '\n' (read_file (Filename.concat dir "certificate.txt"))
    |> List.filter (fun l -> l <> "")
  in
  let results = Hashtbl.create 8 in
  let worst = ref 0 in
  let raise_to n = if n = 1 || (n = 3 && !worst = 0) then worst := n in
  List.iter
    (fun line ->
      match String.split_on_char ' ' line with
      | [ "stage"; name ] ->
          let verdict, db, printed = check_stage dir name in
          Hashtbl.replace results name (db, printed);
          (match verdict with Accepted -> () | Rejected _ -> raise_to 1 | Out _ -> raise_to 3)
      | "chain" :: consumer :: relation :: producer :: presence -> (
          let presence = List.map int_of_string presence in
          match Hashtbl.find_opt results consumer, Hashtbl.find_opt results producer with
          | Some (db, _), Some (_, printed) -> (
              match List.assoc_opt relation db with
              | Some input ->
                  let equal = C.answers_same (List.map (unpack presence) input) printed in
                  Printf.printf "chain %s.%s = %s answers: %s\n%!" consumer relation producer
                    (if equal then "equal" else "differ");
                  if not equal then raise_to 1
              | None -> raise (Bad ("chain relation " ^ relation)))
          | _ -> raise (Bad ("chain before its stages: " ^ line)))
      | _ -> raise (Bad ("certificate line " ^ line)))
    lines;
  exit !worst

let validate path =
  match C.read_grade (read_file path) with
  | C.Inr m -> Printf.printf "out of fragment: %s\n" m; exit 3
  | C.Inl ((p, f), q) -> (
      match C.seq_validate C.concrete_host p f q with
      | None -> print_endline "accepted"
      | Some m -> Printf.printf "rejected: %s\n" m; exit 1)

let () =
  (* The extracted list functions recurse once per row (not tail calls), so
     the stack is as deep as the largest relation and every minor collection
     scans it: a large minor heap makes those collections rare. *)
  Gc.set { (Gc.get ()) with Gc.minor_heap_size = 256 * 1024 * 1024; Gc.stack_limit = 1024 * 1024 * 1024; Gc.space_overhead = 200 };
  try
    match Sys.argv with
    | [| _; "check"; dir |] -> check dir
    | [| _; "validate"; path |] -> validate path
    | _ -> prerr_endline "usage: gpucert check DIR | gpucert validate GRADE"; exit 2
  with
  | Bad m -> Printf.eprintf "gpucert: malformed certificate: %s\n" m; exit 2
  | Sys_error m -> Printf.eprintf "gpucert: %s\n" m; exit 2
