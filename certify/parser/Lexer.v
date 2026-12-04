(** * Lexer for observer token text

    The input is the [stringify!] of a payload: proc-macro tokens printed by
    rustc with spaces between most tokens.  Whitespace separates tokens and
    carries no other meaning.  A multi-character operator is one token only
    when its characters are adjacent ([::], [..=], [..], [==], [!=], [<=],
    [>=], [&&], [||]); this is proc-macro2's [Spacing::Joint], which is what
    syn requires to read them.  Every other punctuation character is its own
    token ([- >] and [->] are both [MINUS GT], as syn's [Token![-]
    Token![>]] reads them).

    Identifiers: [r#x] is the identifier [x] (cq_syntax [symbol_name]) and
    never a keyword; syn's Rust keywords are [KEYWORD] unless the grammar uses
    them ([return], [const]: Physical and IX); the languages' contextual keywords have their own tokens (the
    grammar accepts most of them as names again).  Integer literals: decimal,
    [0x], [0o], [0b], with [_] separators and an optional integer-type suffix,
    read as their value (syn [base10_digits]).  String and character literals
    are [STR] and [CHAR], read as their value's UTF-8 bytes (syn
    [LitStr::value], [LitChar::value]; the escapes of the Rust reference,
    Tokens: backslash before n, r, t, backslash, 0, quote or double quote,
    [x] with two hexadecimal digits up to 7F, [u{..}] with up to six, and a
    backslash line continuation in strings).  Raw and byte strings, floats
    and lifetimes are outside the fragment ([OTHERLIT] or a lexical error).
    Any other character (including non-ASCII outside a literal) is a lexical
    error. *)

From Stdlib Require Import List String Ascii ZArith Bool.
Import ListNotations.
From MiniLinqParser Require Import Grammar.

Local Open Scope char_scope.
Local Open Scope bool_scope.

Definition char_in (c lo hi : ascii) : bool := Ascii.leb lo c && Ascii.leb c hi.
Definition is_digit (c : ascii) : bool := char_in c "0" "9".
Definition is_ident_start (c : ascii) : bool := char_in c "a" "z" || char_in c "A" "Z" || Ascii.eqb c "_".
Definition is_ident_char (c : ascii) : bool := is_ident_start c || is_digit c.
Definition is_space (c : ascii) : bool :=
  Ascii.eqb c " " || Ascii.eqb c "009" || Ascii.eqb c "010" || Ascii.eqb c "013".

Fixpoint span (p : ascii -> bool) (l : list ascii) : list ascii * list ascii :=
  match l with
  | c :: l' => if p c then let '(a, b) := span p l' in (c :: a, b) else ([], l)
  | [] => ([], [])
  end.

Local Open Scope string_scope.

Definition rust_keywords : list string :=
  ["abstract"; "async"; "await"; "become"; "box"; "break"; "const"; "continue"; "crate";
   "do"; "dyn"; "enum"; "extern"; "final"; "fn"; "impl"; "loop"; "macro"; "match";
   "mod"; "move"; "override"; "priv"; "ref"; "return"; "Self"; "self"; "static";
   "super"; "trait"; "try"; "type"; "typeof"; "unsafe"; "unsized"; "use"; "virtual";
   "while"; "yield"].

Definition word_table : list (string * token) :=
  [("_", UNDERSCORE tt); ("as", AS tt); ("else", ELSE tt); ("false", FALSE tt); ("for", FOR tt);
   ("if", IF tt); ("in", IN tt); ("let", LET tt); ("mut", MUT tt); ("pub", PUB tt);
   ("struct", STRUCT tt); ("true", TRUE tt); ("where", WHERE tt);
   ("relational", RELATIONAL tt); ("relation", RELATION tt); ("capture", CAPTURE tt);
   ("rename", RENAME tt); ("constants", CONSTANTS tt); ("unit", UNIT tt);
   ("natural_join", NATURAL_JOIN tt); ("semijoin", SEMIJOIN tt); ("with", WITH tt);
   ("project", PROJECT tt); ("keep", KEEP tt); ("select", SELECT tt); ("guard", GUARD tt);
   ("bind", BIND tt); ("scope", SCOPE tt); ("union", UNION tt); ("block", BLOCK tt);
   ("free", FREE tt); ("interface", INTERFACE tt); ("fallback", FALLBACK tt);
   ("over", OVER tt); ("domain", DOMAIN tt); ("anti", ANTI tt); ("output", OUTPUT tt);
   ("between", BETWEEN tt); ("and", AND tt); ("or", OR tt);
   ("physical", PHYSICAL tt); ("indexes", INDEXES tt); ("return", RETURN tt); ("const", CONST tt);
   ("stream", STREAM tt); ("pipe", PIPE_KW tt); ("canon", CANON tt); ("exists", EXISTS tt);
   ("probe", PROBE tt); ("merge", MERGE tt); ("semi", SEMI_KW tt); ("point", POINT tt);
   ("range", RANGE tt); ("first", FIRST tt); ("smallest", SMALLEST tt); ("eager", EAGER tt);
   ("lazy", LAZY tt); ("any", ANY tt); ("all", ALL tt); ("fused", FUSED tt);
   ("consumer", CONSUMER tt); ("canonical", CANONICAL tt); ("dedup", DEDUP tt);
   ("declared_evidence", DECLARED_EVIDENCE tt); ("group", GROUP tt); ("by", BY tt)].

Definition word (w : string) : token :=
  match find (fun e => String.eqb (fst e) w) word_table with
  | Some (_, t) => t
  | None => if existsb (String.eqb w) rust_keywords then KEYWORD tt else IDENT w
  end.

(** ** Integer literals *)

Definition digit_value (c : ascii) : Z :=
  let n := Z.of_N (N_of_ascii c) in
  if is_digit c then n - 48
  else if char_in c "a" "f" then n - 87
  else if char_in c "A" "F" then n - 55
  else 99.

Definition int_suffixes : list string :=
  [""; "i8"; "i16"; "i32"; "i64"; "i128"; "isize"; "u8"; "u16"; "u32"; "u64"; "u128"; "usize"].

Local Open Scope char_scope.

(** The digits of [l] in [base] (with [_] separators) and the rest. *)
Definition int_digits (base : Z) (l : list ascii) : list ascii * list ascii :=
  span (fun c => Ascii.eqb c "_" || (is_ident_char c && (digit_value c <? base)%Z)) l.

(** [Some z] when the word [w] (digits, letters, [_]) is an integer literal. *)
Definition int_literal (w : list ascii) : option Z :=
  let '(base, body) :=
    match w with
    | "0" :: "x" :: r => (16%Z, r)
    | "0" :: "o" :: r => (8%Z, r)
    | "0" :: "b" :: r => (2%Z, r)
    | _ => (10%Z, w)
    end in
  let '(ds, suffix) := int_digits base body in
  let ds := filter (fun c => negb (Ascii.eqb c "_")) ds in
  if (match ds with [] => true | _ => false end)
     || negb (existsb (String.eqb (string_of_list_ascii suffix)) int_suffixes)%string
  then None
  else Some (fold_left (fun z c => z * base + digit_value c)%Z ds 0%Z).

(** ** String and character literals *)

Definition hex_digit (c : ascii) : option Z :=
  if is_ident_char c && (digit_value c <? 16)%Z then Some (digit_value c) else None.

Definition byte (n : Z) : ascii := ascii_of_N (Z.to_N n).

(** The UTF-8 bytes of the scalar value [n] (not a surrogate). *)
Definition utf8 (n : Z) : option (list ascii) :=
  if (n <? 0)%Z then None
  else if (n <? 128)%Z then Some [byte n]
  else if (n <? 2048)%Z then Some [byte (192 + n / 64); byte (128 + n mod 64)]
  else if (n <? 65536)%Z then
    if ((55296 <=? n) && (n <=? 57343))%Z then None
    else Some [byte (224 + n / 4096); byte (128 + (n / 64) mod 64); byte (128 + n mod 64)]
  else if (n <? 1114112)%Z then
    Some [byte (240 + n / 262144); byte (128 + (n / 4096) mod 64);
          byte (128 + (n / 64) mod 64); byte (128 + n mod 64)]
  else None.

(** One escape after its [\]: the bytes it denotes and the rest. *)
Definition escape1 (c : ascii) (r : list ascii) : option (list ascii * list ascii) :=
  if Ascii.eqb c "n" then Some (["010"], r)
  else if Ascii.eqb c "r" then Some (["013"], r)
  else if Ascii.eqb c "t" then Some (["009"], r)
  else if Ascii.eqb c "\" then Some (["\"], r)
  else if Ascii.eqb c "0" then Some (["000"], r)
  else if Ascii.eqb c "'" then Some (["'"], r)
  else if Ascii.eqb c """" then Some ([""""], r)
  else if Ascii.eqb c "x" then
    match r with
    | h1 :: h2 :: r' =>
        match hex_digit h1, hex_digit h2 with
        | Some a, Some b => if (a * 16 + b <? 128)%Z then Some ([byte (a * 16 + b)], r') else None
        | _, _ => None
        end
    | _ => None
    end
  else if Ascii.eqb c "u" then
    match r with
    | "{" :: r' =>
        let '(ds, r'') := span (fun c => Ascii.eqb c "_" || match hex_digit c with Some _ => true | None => false end) r' in
        let ds := filter (fun c => negb (Ascii.eqb c "_")) ds in
        match ds, r'' with
        | _ :: _, "}" :: r3 =>
            if (List.length ds <=? 6)%nat then
              option_map (fun bs => (bs, r3))
                (utf8 (fold_left (fun z c => z * 16 + digit_value c)%Z ds 0%Z))
            else None
        | _, _ => None
        end
    | _ => None
    end
  else None.

(** The value of a string literal after its opening quote, and the rest. *)
Fixpoint lex_string (fuel : nat) (l : list ascii) (acc : list ascii) : option (list ascii * list ascii) :=
  match fuel with
  | O => None
  | S f =>
      match l with
      | [] => None
      | """" :: r => Some (rev acc, r)
      | "\" :: "010" :: r => lex_string f (snd (span is_space r)) acc
      | "\" :: c :: r =>
          match escape1 c r with
          | Some (bs, r') => lex_string f r' (rev bs ++ acc)
          | None => None
          end
      | c :: r => lex_string f r (c :: acc)
      end
  end.

(** The number of bytes of the UTF-8 sequence led by [c] (0: not a lead). *)
Definition utf8_len (c : ascii) : nat :=
  let n := N_of_ascii c in
  if (n <? 128)%N then 1 else if (n <? 192)%N then 0 else if (n <? 224)%N then 2
  else if (n <? 240)%N then 3 else if (n <? 248)%N then 4 else 0.

(** After a ['] : a character literal ([CHAR] with its bytes), a lifetime
    ([OTHERLIT]), or a lexical error. *)
Definition lex_quote (l : list ascii) : option (token * list ascii) :=
  match l with
  | "\" :: c :: r =>
      match escape1 c r with
      | Some (bs, "'" :: r') => Some (CHAR (string_of_list_ascii bs), r')
      | _ => None
      end
  | c :: r =>
      let n := utf8_len c in
      match n with
      | O => None
      | S m =>
          match skipn m r with
          | "'" :: r' =>
              if (List.length (firstn m r) =? m)%nat
              then Some (CHAR (string_of_list_ascii (c :: firstn m r)), r')
              else None
          | _ => if is_ident_start c then Some (OTHERLIT tt, snd (span is_ident_char r)) else None
          end
      end
  | [] => None
  end.

(** ** Punctuation *)

Definition punct (l : list ascii) : option (token * list ascii) :=
  match l with
  | ":" :: ":" :: r => Some (COLON2 tt, r)
  | "." :: "." :: "=" :: r => Some (DOTDOTEQ tt, r)
  | "." :: "." :: "." :: r => Some (OTHERPUNCT tt, r)
  | "." :: "." :: r => Some (DOTDOT tt, r)
  | "=" :: "=" :: r => Some (EQEQ tt, r)
  | "!" :: "=" :: r => Some (NE tt, r)
  | "<" :: "=" :: r => Some (LE tt, r)
  | ">" :: "=" :: r => Some (GE tt, r)
  | "&" :: "&" :: r => Some (ANDAND tt, r)
  | "|" :: "|" :: r => Some (OROR tt, r)
  | c :: r =>
      option_map (fun t => (t, r))
        (if Ascii.eqb c ":" then Some (COLON tt)
         else if Ascii.eqb c "." then Some (DOT tt)
         else if Ascii.eqb c "=" then Some (EQ tt)
         else if Ascii.eqb c "!" then Some (BANG tt)
         else if Ascii.eqb c "<" then Some (LT tt)
         else if Ascii.eqb c ">" then Some (GT tt)
         else if Ascii.eqb c "&" then Some (AMP tt)
         else if Ascii.eqb c "|" then Some (PIPE tt)
         else if Ascii.eqb c ";" then Some (SEMI tt)
         else if Ascii.eqb c "," then Some (COMMA tt)
         else if Ascii.eqb c "+" then Some (PLUS tt)
         else if Ascii.eqb c "-" then Some (MINUS tt)
         else if Ascii.eqb c "*" then Some (STAR tt)
         else if Ascii.eqb c "/" then Some (SLASH tt)
         else if Ascii.eqb c "%" then Some (PERCENT tt)
         else if Ascii.eqb c "@" then Some (AT tt)
         else if Ascii.eqb c "#" then Some (POUND tt)
         else if Ascii.eqb c "(" then Some (LPAREN tt)
         else if Ascii.eqb c ")" then Some (RPAREN tt)
         else if Ascii.eqb c "[" then Some (LBRACK tt)
         else if Ascii.eqb c "]" then Some (RBRACK tt)
         else if Ascii.eqb c "{" then Some (LBRACE tt)
         else if Ascii.eqb c "}" then Some (RBRACE tt)
         else if Ascii.eqb c "?" || Ascii.eqb c "^" || Ascii.eqb c "~" || Ascii.eqb c "$"
         then Some (OTHERPUNCT tt)
         else None)
  | [] => None
  end.

(** ** One token *)

(** The next token and the rest of the input; [None] on a lexical error.
    Whitespace has already been skipped and [l] is not empty. *)
Definition next (l : list ascii) : option (token * list ascii) :=
  match l with
  | "r" :: "#" :: c :: r =>
      if is_ident_start c then
        let '(w, rest) := span is_ident_char (c :: r) in Some (IDENT (string_of_list_ascii w), rest)
      else None
  | """" :: r =>
      option_map (fun '(s, rest) => (STR (string_of_list_ascii s), rest)) (lex_string (S (List.length r)) r [])
  | "'" :: r => lex_quote r
  | c :: r =>
      if is_ident_start c then
        let '(w, rest) := span is_ident_char l in Some (word (string_of_list_ascii w), rest)
      else if is_digit c then
        let '(w, rest) := span is_ident_char l in
        match rest with
        | "." :: d :: rest' =>
            if is_digit d then Some (OTHERLIT tt, snd (span is_ident_char rest'))
            else if Ascii.eqb d "." || is_ident_start d then
              Some (match int_literal w with Some z => INT z | None => OTHERLIT tt end, rest)
            else Some (OTHERLIT tt, d :: rest')
        | ["."] => Some (OTHERLIT tt, [])
        | _ => Some (match int_literal w with Some z => INT z | None => OTHERLIT tt end, rest)
        end
      else punct l
  | [] => None
  end.

Fixpoint lex_list (fuel : nat) (l : list ascii) (acc : list token) : option (list token) :=
  match fuel with
  | O => None
  | S fuel' =>
      match l with
      | [] => Some (rev acc)
      | c :: r =>
          if is_space c then lex_list fuel' r acc
          else match next l with
               | Some (t, rest) => lex_list fuel' rest (t :: acc)
               | None => None
               end
      end
  end.

(** Every step consumes at least one character, so [length + 1] steps suffice. *)
Definition lex (s : string) : option (list token) :=
  let l := list_ascii_of_string s in lex_list (S (List.length l)) l [].

(** ** Printing a token in an error message (diagnostic only) *)

Local Open Scope string_scope.

Definition token_text (t : token) : string :=
  match t with
  | IDENT x => x
  | INT _ => "integer literal"
  | STR _ => "string literal"
  | CHAR _ => "character literal"
  | OTHERLIT _ => "other literal"
  | KEYWORD _ => "Rust keyword"
  | OTHERPUNCT _ => "punctuation"
  | EOF _ => "end of input"
  | SEMI _ => ";" | COMMA _ => "," | COLON _ => ":" | COLON2 _ => "::" | EQ _ => "="
  | EQEQ _ => "==" | NE _ => "!=" | LT _ => "<" | LE _ => "<=" | GT _ => ">" | GE _ => ">="
  | PLUS _ => "+" | MINUS _ => "-" | STAR _ => "*" | SLASH _ => "/" | PERCENT _ => "%"
  | BANG _ => "!" | ANDAND _ => "&&" | OROR _ => "||" | PIPE _ => "|" | AMP _ => "&"
  | DOT _ => "." | DOTDOT _ => ".." | DOTDOTEQ _ => "..=" | AT _ => "@" | POUND _ => "#"
  | UNDERSCORE _ => "_" | LPAREN _ => "(" | RPAREN _ => ")" | LBRACK _ => "["
  | RBRACK _ => "]" | LBRACE _ => "{" | RBRACE _ => "}"
  | t => match find (fun e => match snd e, t with
                              | AS _, AS _ | ELSE _, ELSE _ | FALSE _, FALSE _ | FOR _, FOR _
                              | IF _, IF _ | IN _, IN _ | LET _, LET _ | MUT _, MUT _
                              | PUB _, PUB _ | STRUCT _, STRUCT _ | TRUE _, TRUE _
                              | WHERE _, WHERE _ | RELATIONAL _, RELATIONAL _
                              | RELATION _, RELATION _ | CAPTURE _, CAPTURE _
                              | RENAME _, RENAME _ | CONSTANTS _, CONSTANTS _ | UNIT _, UNIT _
                              | NATURAL_JOIN _, NATURAL_JOIN _ | SEMIJOIN _, SEMIJOIN _
                              | WITH _, WITH _ | PROJECT _, PROJECT _ | KEEP _, KEEP _
                              | SELECT _, SELECT _ | GUARD _, GUARD _ | BIND _, BIND _
                              | SCOPE _, SCOPE _ | UNION _, UNION _ | BLOCK _, BLOCK _
                              | FREE _, FREE _ | INTERFACE _, INTERFACE _
                              | FALLBACK _, FALLBACK _ | OVER _, OVER _ | DOMAIN _, DOMAIN _
                              | ANTI _, ANTI _ | OUTPUT _, OUTPUT _ | BETWEEN _, BETWEEN _
                              | AND _, AND _ | OR _, OR _
                              | PHYSICAL _, PHYSICAL _ | INDEXES _, INDEXES _ | RETURN _, RETURN _
                              | CONST _, CONST _ | STREAM _, STREAM _ | PIPE_KW _, PIPE_KW _
                              | CANON _, CANON _ | EXISTS _, EXISTS _ | PROBE _, PROBE _
                              | MERGE _, MERGE _ | SEMI_KW _, SEMI_KW _ | POINT _, POINT _
                              | RANGE _, RANGE _ | FIRST _, FIRST _ | SMALLEST _, SMALLEST _
                              | EAGER _, EAGER _ | LAZY _, LAZY _ | ANY _, ANY _ | ALL _, ALL _
                              | FUSED _, FUSED _ | CONSUMER _, CONSUMER _
                              | CANONICAL _, CANONICAL _ | DEDUP _, DEDUP _
                              | DECLARED_EVIDENCE _, DECLARED_EVIDENCE _
                              | GROUP _, GROUP _ | BY _, BY _ => true
                              | _, _ => false
                              end) word_table with
         | Some (w, _) => w
         | None => "?"
         end
  end.
