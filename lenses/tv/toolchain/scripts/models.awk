# Puts hand-written models in place of the axioms that Aeneas writes for library
# functions it has no model of.
#
#   gawk -f models.awk -v table=TABLE -v left=UNMODELLED.txt Model.lean
#
# TABLE has a line "NAME <tab> MODULE" for each model. `axiom NAME BINDERS : TYPE`
# becomes `def NAME : ∀ BINDERS, TYPE := @hand_model.NAME`, so Lean itself checks
# that the model has exactly the type that Aeneas derived from the Rust. Axioms
# without a model stay as they are, and their names go to UNMODELLED.txt.

BEGIN {
    FS = "\t"
    printf "" > left
    while ((getline < table) > 0) module[$1] = $2
}

function flush_axiom(    name, rest, i, c, depth) {
    match(block, /^(noncomputable )?axiom [^ \n]+/)
    name = substr(block, RSTART, RLENGTH)
    rest = substr(block, RLENGTH + 1)
    sub(/^(noncomputable )?axiom /, "", name)
    if (name in module) {
        for (i = 1; i <= length(rest); i++) {
            c = substr(rest, i, 1)
            if (index("([{⦃", c)) depth++
            else if (index(")]}⦄", c)) depth--
            else if (c == ":" && depth == 0) break
        }
        printf "def %s :", name
        if (substr(rest, 1, i - 1) ~ /[^ \n]/) printf " ∀%s,", substr(rest, 1, i - 1)
        printf "%s :=\n  @hand_model.%s\n", substr(rest, i + 1), name
    } else {
        print block
        print name >> left
    }
    block = ""
}

block != "" {
    if ($0 == "") { flush_axiom(); print } else block = block "\n" $0
    next
}
/^(noncomputable )?axiom / { block = $0; next }
{ print }
/^public import Aeneas$/ {
    n = asorti(module, names)
    for (i = 1; i <= n; i++) print "public import " module[names[i]]
}
END { if (block != "") flush_axiom() }
