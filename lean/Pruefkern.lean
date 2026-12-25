/-!
Eine zusätzliche Empfehlung für die Verarbeitung von Prüfberichten.
Die Eingabe beginnt bei den Befunden. Ob die Regeln zur Rechnung passen
und ob ein Befund sachlich stimmt, muss der Prüfer davor klären.
-/
namespace Pruefkern

inductive Decision where
  | accept
  | reject
  | review
  deriving DecidableEq

inductive Finding where
  /-- Ist dieselbe Meldung laut Regel bzw. nach Konfiguration ein Fehler? -/
  | message (ruleError blocking : Bool)
  /-- Ein Prüfschritt ist abgebrochen oder nicht anwendbar. -/
  | uncertain
  deriving DecidableEq

def start (matched : Bool) : Decision :=
  if matched then .accept else .review

/-- Auch ein später Abbruch hebt eine vorläufige Ablehnung auf. -/
def step (prior : Decision) (finding : Finding) : Decision :=
  match prior, finding with
  | .review, _ => .review
  | _, .message false false => prior
  | _, .message true true => .reject
  | _, _ => .review

def assess (matched : Bool) (findings : List Finding) : Decision :=
  findings.foldl step (start matched)

/-- Eine eindeutige Meldung ist auf beiden Seiten gleich eingestuft,
    soweit es um die Frage Fehler oder kein Fehler geht. -/
def Clear (f : Finding) : Prop :=
  f = .message false false ∨ f = .message true true

private theorem fold_reject (fs : List Finding) (s : Decision) :
    fs.foldl step s = .reject ↔
      s ≠ .review ∧ (∀ f ∈ fs, Clear f) ∧ (s = .reject ∨ .message true true ∈ fs) := by
  induction fs generalizing s with
  | nil => cases s <;> simp
  | cons f fs ih =>
    rw [List.foldl_cons, ih]
    cases f with
    | uncertain => cases s <;> simp [step, Clear]
    | message a b => cases a <;> cases b <;> cases s <;> simp [step, Clear]

/-- Für jede Länge und Reihenfolge braucht die Ablehnung einen konkreten,
    beidseitig als Fehler eingestuften Befund und eine eindeutige Prüfung. -/
theorem reject_iff (matched : Bool) (fs : List Finding) :
    assess matched fs = .reject ↔
      matched = true ∧ (∀ f ∈ fs, Clear f) ∧ .message true true ∈ fs := by
  cases matched <;> simp [assess, fold_reject, start]

private theorem fold_accept (fs : List Finding) (s : Decision) :
    fs.foldl step s = .accept ↔ s = .accept ∧ ∀ f ∈ fs, f = .message false false := by
  induction fs generalizing s with
  | nil => simp
  | cons f fs ih =>
    rw [List.foldl_cons, ih]
    cases f with
    | uncertain => cases s <;> simp [step]
    | message a b => cases a <;> cases b <;> cases s <;> simp [step]

theorem accept_iff (matched : Bool) (fs : List Finding) :
    assess matched fs = .accept ↔ matched = true ∧ ∀ f ∈ fs, f = .message false false := by
  cases matched <;> simp [assess, fold_accept, start]

theorem unclear_requires_review (matched : Bool) (fs : List Finding)
    (h : matched = false ∨ ∃ f ∈ fs, ¬ Clear f) : assess matched fs = .review := by
  cases e : assess matched fs with
  | review => rfl
  | accept =>
    obtain ⟨hm, all⟩ := (accept_iff matched fs).mp e
    rcases h with no | ⟨f, mem, bad⟩
    · simp [hm] at no
    · exact (bad (.inl (all f mem))).elim
  | reject =>
    obtain ⟨hm, all, _⟩ := (reject_iff matched fs).mp e
    rcases h with no | ⟨f, mem, bad⟩
    · simp [hm] at no
    · exact (bad (all f mem)).elim

end Pruefkern
