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
    | '"' ->
        (* A quoted string, backslash escaping the next character: read as
           the atom of its contents behind a leading double quote. *)
        incr pos;
        let b = Buffer.create 16 in
        Buffer.add_char b '"';
        let rec loop () =
          if !pos >= n then raise (Error "unclosed string");
          match s.[!pos] with
          | '"' -> incr pos
          | '\\' when !pos + 1 < n -> Buffer.add_char b s.[!pos + 1]; pos := !pos + 2; loop ()
          | c -> Buffer.add_char b c; incr pos; loop ()
        in
        loop ();
        Atom (Buffer.contents b)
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

(* A quoted string's text (the inverse of the reader's [\c] escapes). *)
let quote (s : string) : string =
  let b = Buffer.create (String.length s + 2) in
  Buffer.add_char b '"';
  String.iter (fun c -> if c = '"' || c = '\\' then Buffer.add_char b '\\'; Buffer.add_char b c) s;
  Buffer.add_char b '"';
  Buffer.contents b

(* [Some s] when the atom is a quoted string with contents [s]. *)
let unquote (a : string) : string option =
  if a <> "" && a.[0] = '"' then Some (String.sub a 1 (String.length a - 1)) else None

let rec to_string = function
  | Atom a -> (match unquote a with Some s -> quote s | None -> a)
  | List l -> "(" ^ String.concat " " (List.map to_string l) ^ ")"
