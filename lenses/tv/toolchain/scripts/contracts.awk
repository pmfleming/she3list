# Turns the contracts in a Rust file's doc comments into a Lean specification.
#
#   gawk -f contracts.awk -v ns=NS -v model=MODULE -v index_file=OUT.tsv lib.rs
#
# Prints the specification: one theorem per contract, with no proof. Writes
# "ID <tab> theorem <tab> function <tab> file:line" for each contract to `index_file`.
# Exits 1, saying why, on anything it does not fully understand.
#
# A contract is:   /// # Contract SOME-ID-1
#                  /// Promise: one sentence, possibly over several lines.
#                  /// ```lean contract
#                  /// theorem name (args) :
#                  ///     statement
#                  /// ```
# in the doc comment of the function it is about.

function fail(msg) {
    print FILENAME ":" FNR ": " msg > "/dev/stderr"
    failed = 1
    exit 1
}

BEGIN {
    printf "" > index_file
}

/^[ \t]*\/\/\// {
    text = $0
    sub(/^[ \t]*\/\/\/ ?/, "", text)

    if (in_block) {
        if (text ~ /^```/) {
            in_block = 0
            if (body !~ /^theorem [A-Za-z_][A-Za-z0-9_']*[ \n(:]/)
                fail(id ": the block must hold exactly one `theorem`")
            # A statement must stay a statement: no proof, and no second command.
            if (body ~ /:=|--|\/-|(^|[^A-Za-z0-9_.])(sorry|axiom|by|end|namespace|open|import|macro|syntax|notation|elab|set_option|attribute|instance|def|abbrev|example|lemma)([^A-Za-z0-9_]|$)/)
                fail(id ": only a statement is allowed in a contract, with no proof or other command")
            rest = substr(body, 9)
            if (rest ~ /(^|[^A-Za-z0-9_.])theorem([^A-Za-z0-9_]|$)/)
                fail(id ": the block must hold exactly one `theorem`")
            name = rest
            sub(/[ \n(:].*/, "", name)
            if (name in seen_theorem) fail(id ": theorem " name " is already used")
            seen_theorem[name] = 1
            n++
            ids[n] = id; names[n] = name; bodies[n] = body; lines[n] = block_line
            if (promise == "") fail(id ": no `Promise:` line before the statement")
            promises[n] = promise
            pending[++n_pending] = n
            id = ""
        } else {
            body = body (body == "" ? "" : "\n") text
        }
        next
    }
    if (text ~ /^# Contract /) {
        if (id != "") fail(id ": contract has no `lean contract` block")
        id = text
        sub(/^# Contract /, "", id)
        if (id !~ /^[A-Z][A-Z0-9]*(-[A-Z0-9]+)*-[0-9]+$/) fail("bad contract ID `" id "`")
        if (id in seen_id) fail("contract ID " id " is already used")
        seen_id[id] = 1
        promise = ""; in_promise = 0
        next
    }
    if (text ~ /^```lean contract$/) {
        if (id == "") fail("a `lean contract` block needs a `# Contract ID` heading")
        in_block = 1; body = ""; block_line = FNR; in_promise = 0
        next
    }
    if (text ~ /^Promise: /) {
        promise = substr(text, 10); in_promise = 1
        next
    }
    if (in_promise) {
        if (text == "") in_promise = 0
        else promise = promise " " text
    }
    next
}

{
    if (in_block) fail(id ": the `lean contract` block is not closed")
    if (id != "") fail(id ": contract has no `lean contract` block")
}

match($0, /^[ \t]*(pub(\([a-z]+\))? )?(const )?fn ([A-Za-z_][A-Za-z0-9_]*)/, m) {
    for (i = 1; i <= n_pending; i++) {
        c = pending[i]
        # The statement has to be about the function it is attached to.
        if (!match(bodies[c], "(^|[^A-Za-z0-9_'])" m[4] "([^A-Za-z0-9_']|$)"))
            fail(ids[c] ": the statement never mentions " m[4])
        printf "%s\t%s\t%s\t%s:%d\n", ids[c], names[c], m[4], FILENAME, lines[c] >> index_file
    }
    if (n_pending == 0 && $0 ~ /^pub /) print "note: " FILENAME ":" FNR ": " m[4] " has no contract" > "/dev/stderr"
    n_pending = 0
    next
}

/^[ \t]*(#\[|$)/ { next }

n_pending > 0 { fail(ids[pending[1]] ": contract is not attached to a function") }

END {
    if (failed) exit 1
    if (in_block || id != "" || n_pending > 0) { print FILENAME ": unfinished contract at the end of the file" > "/dev/stderr"; exit 1 }
    if (n == 0) { print FILENAME ": no contracts found" > "/dev/stderr"; exit 1 }
    print "-- Generated from the contracts in the Rust source. Do not edit."
    print "-- Every `sorry` stands for a proof that Proof.lean must supply."
    print "import " model
    print "open Aeneas"
    print "namespace " ns
    for (i = 1; i <= n; i++) {
        print ""
        print "/-- " ids[i] ": " promises[i] " -/"
        print bodies[i] " :="
        print "  sorry"
    }
    print ""
    print "end " ns
}
