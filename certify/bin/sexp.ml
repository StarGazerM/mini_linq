(* A minimal S-expression reader.  Untrusted input plumbing: it is NOT part of
   the verified code (see certify/README.md, "Trusted base"). *)

type t = Atom of string | List of t list

exception Error of string

let is_space c = c = ' ' || c = '\t' || c = '\n' || c = '\r'

let parse (s : string) : t list =
  let n = String.length s in
  let pos = ref 0 in
  let rec skip () =
    if !pos < n then
      if is_space s.[!pos] then (incr pos; skip ())
      else if s.[!pos] = ';' then begin
        while !pos < n && s.[!pos] <> '\n' do incr pos done;
        skip ()
      end
  in
  let rec expr () =
    skip ();
    if !pos >= n then raise (Error "unexpected end of input");
    match s.[!pos] with
    | '(' ->
        incr pos;
        let items = ref [] in
        let rec loop () =
          skip ();
          if !pos >= n then raise (Error "unclosed parenthesis");
          if s.[!pos] = ')' then incr pos
          else begin
            items := expr () :: !items;
            loop ()
          end
        in
        loop ();
        List (List.rev !items)
    | ')' -> raise (Error (Printf.sprintf "unexpected ')' at offset %d" !pos))
    | _ ->
        let start = !pos in
        while !pos < n && not (is_space s.[!pos]) && s.[!pos] <> '(' && s.[!pos] <> ')'
              && s.[!pos] <> ';' do
          incr pos
        done;
        Atom (String.sub s start (!pos - start))
  in
  let rec all acc =
    skip ();
    if !pos >= n then List.rev acc else all (expr () :: acc)
  in
  all []

let rec to_string = function
  | Atom a -> a
  | List l -> "(" ^ String.concat " " (List.map to_string l) ^ ")"
