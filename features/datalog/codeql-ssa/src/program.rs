//! CodeQL's dataflow SSA for C/C++ (`Ssa::Make<Location, IRCfg, SsaInput>`, shared `Ssa.qll` of
//! CLI 2.25.5 / `codeql-cli/v2.25.5`; rule comments cite its lines as `S:<line>`). Frontier: the
//! `SsaInput` relations (`variableRead`, `variableWrite`), the CFG (successor, immediate dominator,
//! dominance frontier), the three `RankRefs::refRank` RANK outputs and the newtype ids of
//! `TWriteDef` / `TPhiNode` / `TPhiReadNode`. The key sets of the three newtypes (which SSA
//! definitions exist, including the iterated-dominance-frontier phi recursion) are computed here;
//! the ids are only looked up by key. Reference kinds: `k.rd` read, `k.wf` write (false),
//! `k.wt` write (true), `k.df` def; ranks and block indices are raw integers (`k.m1` = −1).

/// Instantiate the program with a compiler pipeline.
#[macro_export]
macro_rules! ssa_engine {
    ($name:ident, pipeline { $($pipeline:tt)* }) => {
pub fn $name(facts: $crate::Facts) -> $crate::Results {
    let k = facts.k;
    let (
        VarRef, LvMax, Fr, LiveEntry, LiveExit, LAR, LAW, InDefDF, WriteKey, PhiKey, DefAt,
        UncertainDef, SdRef, SdMax, SDRR, SdLT, ReachesEnd, Within, SdRead, SsaRead, PhiHasInput,
        InReadDF, SynthPhiRead, DefExtAt, AdRef, AdMax, AdLT, RRE, AdjRead, AdjPhi,
        GAPID, RBE, PIHR, GCBT, PIGE, RPI, PSPI, PSTR, Uniq, ExprKey, DefNodeKey, InputKey, FOO, FFR,
        FIP, LFS,
    ) = cq_datalog::datalog! {
    pipeline { $($pipeline)* }
    struct CodeqlSsa;
    // ---- frontier ----
    relation VarRead(bb:u32,i:u32,v:u32,c:u32) = (facts.sh_varRead);
    relation VarWrite(bb:u32,i:u32,v:u32,c:u32) = (facts.sh_varWrite);
    relation Succ(bb:u32,s:u32) = (facts.sh_succ);
    relation Idom(bb:u32,d:u32) = (facts.sh_idom);
    relation Df(a:u32,b:u32) = (facts.sh_df);
    relation LvRank(bb:u32,i:u32,v:u32,kd:u32,r:u32) = (facts.in_lvRank);
    relation SdRank(bb:u32,i:u32,v:u32,kd:u32,r:u32) = (facts.in_sdRank);
    relation AdRank(bb:u32,i:u32,v:u32,kd:u32,r:u32) = (facts.in_adRank);
    relation WriteId(d:u32,v:u32,bb:u32,i:u32) = (facts.in_writeId);
    relation PhiId(d:u32,v:u32,bb:u32) = (facts.in_phiId);
    relation PhiReadId(d:u32,v:u32,bb:u32) = (facts.in_phiReadId);
    relation Instr(bb:u32,i:u32,e:u32) = (facts.sh_instr);
    relation GuardEdge(bb1:u32,bb2:u32) = (facts.sh_guardEdge);
    relation DomEdge(bb1:u32,bb2:u32) = (facts.sh_domEdge);
    relation ExprNodeId(n:u32,e:u32,p:u32) = (facts.in_exprNodeId);
    relation DefNodeId(n:u32,d:u32) = (facts.in_defNodeId);
    relation InputNodeId(n:u32,phi:u32,input:u32) = (facts.in_inputNodeId);
    // ---- CFG and rank projections ----
    relation Pred(s:u32,bb:u32);
    relation LvR(bb:u32,v:u32,r:u32);
    relation LvReadR(bb:u32,v:u32,r:u32);
    relation LvNonUw(bb:u32,v:u32,r:u32);
    relation LvNotWt(bb:u32,v:u32,r:u32);
    relation SdR(bb:u32,v:u32,r:u32);
    relation SdReadR(bb:u32,v:u32,r:u32);
    relation AdR(bb:u32,v:u32,r:u32);
    // ---- Liveness (S:339-416) ----
    relation VarRef(bb:u32,i:u32,v:u32,kd:u32);
    relation VarRefBlk(bb:u32,v:u32);
    relation LvMax(bb:u32,v:u32,r:u32);
    relation Lead(bb:u32,v:u32,r:u32);
    relation Fr(bb:u32,v:u32,r:u32);
    relation FrAny(bb:u32,v:u32);
    relation LiveEntry(bb:u32,v:u32);
    relation LiveExit(bb:u32,v:u32);
    relation LAR(bb:u32,v:u32,r:u32);
    relation LAW(bb:u32,i:u32,v:u32);
    // ---- SSA definitions (S:420-475): key sets computed, ids looked up ----
    relation WriteKey(v:u32,bb:u32,i:u32);
    relation DefBlock(v:u32,bb:u32);
    relation InDefDF(bb:u32,v:u32);
    relation PhiKey(v:u32,bb:u32);
    relation DefAt(d:u32,v:u32,bb:u32,i:u32);
    relation HasDef(v:u32,bb:u32);
    relation PhiDefAt(d:u32,v:u32,bb:u32);
    relation UncertainDef(d:u32);
    // ---- SsaDefReaches (S:477-580) ----
    relation SdRef(bb:u32,i:u32,v:u32,kd:u32);
    relation SdMax(bb:u32,v:u32,r:u32);
    relation SDRR(bb:u32,d:u32,r:u32,v:u32);
    relation SdLT(idom:u32,bb:u32,v:u32);
    relation ReachesEnd(bb:u32,d:u32,v:u32);
    relation Within(v:u32,d:u32,bb:u32,i:u32);
    relation WithinAny(v:u32,bb:u32,i:u32);
    relation SdRead(v:u32,d:u32,bb:u32,i:u32);
    relation VarReadAt(bb:u32,i:u32,v:u32);
    relation SsaRead(v:u32,d:u32,bb:u32,i:u32);
    relation PhiHasInput(phi:u32,inp:u32,bb:u32);
    // ---- phi reads (S:432-473) ----
    relation RdBlk(v:u32,bb:u32);
    relation CertRdBlk(bb:u32,v:u32);
    relation WrBlk(bb:u32,v:u32);
    relation InReadDF(bb:u32,v:u32);
    relation SynthPhiRead(bb:u32,v:u32);
    relation DefExtAt(d:u32,v:u32,bb:u32,i:u32);
    // ---- AdjacentSsaRefs (S:582-664) ----
    relation AdRef(bb:u32,i:u32,v:u32,kd:u32);
    relation AdRefBlk(bb:u32,v:u32);
    relation AdMax(bb:u32,v:u32,r:u32);
    relation AdLT(idom:u32,bb:u32,v:u32);
    relation RRE(bbRef:u32,i:u32,bb:u32,v:u32);
    relation AdjRead(bb1:u32,i1:u32,bb2:u32,i2:u32,v:u32);
    relation AdjPhi(bb:u32,i:u32,input:u32,bbPhi:u32,v:u32);
    // ---- DataFlowIntegration (S:1486-1979) ----
    relation PhiExtAt(phi:u32,v:u32,bb:u32);
    relation GAPID(phi:u32,bb:u32,d:u32);
    relation PhiIn(phi:u32,input:u32,bbPhi:u32);
    relation EdgeC(input:u32,bbPhi:u32);
    relation Up(input:u32,bbPhi:u32,x:u32);
    relation BackEdge(input:u32,bbPhi:u32);
    relation RBE(phi:u32,input:u32);
    relation RBEAny(phi:u32);
    relation InstrAt(bb:u32,i:u32);
    relation HasReadDef(d:u32);
    relation PIHR(phi:u32,input:u32);
    relation GCBT(bb:u32);
    relation GEID(bb:u32,d:u32);
    relation PGE(phi:u32,input:u32,prev:u32);
    relation GW(input:u32,prev:u32,x:u32);
    relation GReach(input:u32,prev:u32);
    relation PIGE(phi:u32,input:u32);
    relation RPI(phi:u32,input:u32);
    relation PSPI(phi:u32,phi2:u32,input:u32,rel:u32);
    relation UDefAt(d:u32,v:u32,bb:u32,i:u32);
    relation PSTR(phi:u32,bb:u32,i:u32,u:u32);
    relation E1(phi:u32,phi2:u32,input:u32);
    relation E1p(phi:u32,phi2:u32);
    relation E2(phi:u32,phi2:u32);
    relation E3(phi:u32,bb:u32,i:u32,u:u32);
    relation E3b(phi:u32,bb:u32);
    relation E3bi(phi:u32,bb:u32,i:u32);
    relation Any1(phi:u32);
    relation Any2(phi:u32);
    relation Any3(phi:u32);
    relation Two(phi:u32);
    relation Uniq(phi:u32);
    relation ReadExpr(e:u32);
    relation ExprKey(e:u32,p:u32);
    relation DefNodeKey(d:u32);
    relation InputKey(phi:u32,input:u32);
    relation ExprNode(n:u32,e:u32,p:u32);
    relation DefNode(n:u32,d:u32);
    relation InputNode(n:u32,phi:u32,input:u32);
    relation ReadsAtE(e:u32,bb:u32,i:u32,v:u32);
    relation ReadsAt(n:u32,bb:u32,i:u32,v:u32);
    relation FOO(n:u32,v:u32,bb:u32,i:u32,u:u32);
    relation AdjPhiNR(bbPhi:u32,v:u32,bb1:u32,i1:u32);
    relation FFR(v:u32,bb1:u32,i1:u32,n:u32);
    relation FIP(phi:u32,v:u32,bbPhi:u32,n:u32);
    relation LFS(v:u32,from:u32,to:u32,u:u32);
    output VarRef, LvMax, Fr, LiveEntry, LiveExit, LAR, LAW, InDefDF, WriteKey, PhiKey, DefAt,
        UncertainDef, SdRef, SdMax, SDRR, SdLT, ReachesEnd, Within, SdRead, SsaRead, PhiHasInput,
        InReadDF, SynthPhiRead, DefExtAt, AdRef, AdMax, AdLT, RRE, AdjRead, AdjPhi,
        GAPID, RBE, PIHR, GCBT, PIGE, RPI, PSPI, PSTR, Uniq, ExprKey, DefNodeKey, InputKey, FOO, FFR,
        FIP, LFS;

    Pred(s,bb) :- Succ(bb,s);
    LvR(bb,v,r) :- LvRank(bb,_,v,_,r);
    LvReadR(bb,v,r) :- LvRank(bb,_,v,k.rd,r);
    LvNonUw(bb,v,r) :- LvRank(bb,_,v,kd,r), where kd != k.wf;
    LvNotWt(bb,v,r) :- LvRank(bb,_,v,kd,r), where kd != k.wt;
    SdR(bb,v,r) :- SdRank(bb,_,v,_,r);
    SdReadR(bb,v,r) :- SdRank(bb,_,v,k.rd,r);
    AdR(bb,v,r) :- AdRank(bb,_,v,_,r);

    // varRef (S:343-347).
    VarRef(bb,i,v,k.rd) :- VarRead(bb,i,v,_);
    VarRef(bb,i,v,k.wf) :- VarWrite(bb,i,v,k.f);
    VarRef(bb,i,v,k.wt) :- VarWrite(bb,i,v,k.t);
    VarRefBlk(bb,v) :- VarRef(bb,_,v,_);
    // maxRefRank (S:329-332): the rank with no successor rank.
    LvMax(bb,v,r) :- LvR(bb,v,r), let r1: u32 = *r + 1, !LvR(bb,v,r1);
    // firstReadOrCertainWrite (S:363-371) = min rank whose kind is not write (false): walk the
    // leading run of write (false) ranks from rank 1.
    Lead(bb,v,k.one) :- LvR(bb,v,k.one);
    Lead(bb,v,r1) :- Lead(bb,v,r), !LvNonUw(bb,v,r), let r1: u32 = *r + 1, LvR(bb,v,r1);
    Fr(bb,v,r) :- Lead(bb,v,r), LvNonUw(bb,v,r);
    FrAny(bb,v) :- Fr(bb,v,_);
    // liveAtEntry / liveAtExit (S:376-389).
    LiveEntry(bb,v) :- Fr(bb,v,r), LvReadR(bb,v,r);
    LiveEntry(bb,v) :- LiveExit(bb,v), !FrAny(bb,v);
    LiveExit(bb,v) :- LiveEntry(s,v), Pred(s,bb);
    // liveAtRank (S:394-407): live at the last rank when live at exit, at reads, and at the rank
    // before a live rank whose kind is not write (true).
    LAR(bb,v,r) :- LvMax(bb,v,r), LiveExit(bb,v);
    LAR(bb,v,r) :- LvReadR(bb,v,r);
    LAR(bb,v,r) :- LAR(bb,v,r1), LvNotWt(bb,v,r1), let r: u32 = *r1 - 1, LvR(bb,v,r);
    // liveAfterWrite (S:413-415).
    LAW(bb,i,v) :- LvRank(bb,i,v,k.wf,r), LAR(bb,v,r);
    LAW(bb,i,v) :- LvRank(bb,i,v,k.wt,r), LAR(bb,v,r);

    // TWriteDef (S:465-468): written and live after the write.
    WriteKey(v,bb,i) :- VarWrite(bb,i,v,_), LAW(bb,i,v);
    // TPhiNode (S:469-472) with inDefDominanceFrontier (S:425-430) over write and phi definitions.
    DefBlock(v,bb) :- WriteKey(v,bb,_);
    DefBlock(v,bb) :- PhiKey(v,bb);
    InDefDF(bb,v) :- DefBlock(v,defbb), Df(defbb,bb);
    PhiKey(v,bb) :- InDefDF(bb,v), LiveEntry(bb,v);
    // Definition.definesAt (S:790-794): ids of the computed keys.
    DefAt(d,v,bb,i) :- WriteKey(v,bb,i), WriteId(d,v,bb,i);
    PhiDefAt(d,v,bb) :- PhiKey(v,bb), PhiId(d,v,bb);
    DefAt(d,v,bb,k.m1) :- PhiDefAt(d,v,bb);
    HasDef(v,bb) :- DefAt(_,v,bb,_);
    // UncertainWriteDefinition (S:828-835).
    UncertainDef(d) :- WriteKey(v,bb,i), VarWrite(bb,i,v,k.f), WriteId(d,v,bb,i);

    // SsaDefReaches::ssaRef (S:487-496).
    SdRef(bb,i,v,k.rd) :- VarRead(bb,i,v,_);
    SdRef(bb,i,v,k.rd) :- VarWrite(bb,i,v,k.f);
    SdRef(bb,i,v,k.df) :- DefAt(_,v,bb,i);
    SdMax(bb,v,r) :- SdR(bb,v,r), let r1: u32 = *r + 1, !SdR(bb,v,r1);
    // ssaDefReachesRank (S:504-512).
    SDRR(bb,d,r,v) :- SdRank(bb,i,v,k.df,r), DefAt(d,v,bb,i);
    SDRR(bb,d,r1,v) :- SDRR(bb,d,r,v), let r1: u32 = *r + 1, SdReadR(bb,v,r1);
    // liveThrough (S:519-523).
    SdLT(idom,bb,v) :- LiveExit(bb,v), !HasDef(v,bb), Idom(bb,idom);
    // ssaDefReachesEndOfBlock (S:531-548).
    ReachesEnd(bb,d,v) :- SdMax(bb,v,r), SDRR(bb,d,r,v), LiveExit(bb,v);
    ReachesEnd(bb,d,v) :- ReachesEnd(idom,d,v), SdLT(idom,bb,v);
    // ssaDefReachesReadWithinBlock (S:554-559).
    Within(v,d,bb,i) :- SDRR(bb,d,r,v), SdRank(bb,i,v,k.rd,r);
    WithinAny(v,bb,i) :- Within(v,_,bb,i);
    // SsaDefReaches::ssaDefReachesRead (S:566-572).
    SdRead(v,d,bb,i) :- Within(v,d,bb,i);
    SdRead(v,d,bb,i) :- SdRef(bb,i,v,k.rd), !WithinAny(v,bb,i), Idom(bb,idom), ReachesEnd(idom,d,v);
    // ssaDefReachesRead (S:766-769).
    VarReadAt(bb,i,v) :- VarRead(bb,i,v,_);
    SsaRead(v,d,bb,i) :- SdRead(v,d,bb,i), VarReadAt(bb,i,v);
    // phiHasInputFromBlock (S:753-759).
    PhiHasInput(phi,inp,bb) :- PhiDefAt(phi,v,bbDef), Pred(bbDef,bb), ReachesEnd(bb,inp,v);

    // inReadDominanceFrontier (S:437-446) and synthPhiRead (S:456-461).
    RdBlk(v,bb) :- SsaRead(v,_,bb,_);
    CertRdBlk(bb,v) :- VarRead(bb,_,v,k.t);
    WrBlk(bb,v) :- VarWrite(bb,_,v,_);
    InReadDF(bb,v) :- RdBlk(v,readbb), CertRdBlk(readbb,v), !WrBlk(readbb,v), Df(readbb,bb);
    InReadDF(bb,v) :- SynthPhiRead(readbb,v), !VarRefBlk(readbb,v), Df(readbb,bb);
    SynthPhiRead(bb,v) :- InReadDF(bb,v), LiveEntry(bb,v), !PhiKey(v,bb);
    // DefinitionExt.definesAt (S:852-856).
    DefExtAt(d,v,bb,i) :- DefAt(d,v,bb,i);
    DefExtAt(d,v,bb,k.m1) :- SynthPhiRead(bb,v), PhiReadId(d,v,bb);

    // AdjacentSsaRefs::ssaRef (S:593-604).
    AdRef(bb,i,v,k.rd) :- VarRead(bb,i,v,k.t);
    AdRef(bb,i,v,k.rd) :- VarWrite(bb,i,v,k.f);
    AdRef(bb,i,v,k.df) :- DefAt(_,v,bb,i);
    AdRef(bb,k.m1,v,k.df) :- SynthPhiRead(bb,v);
    AdRefBlk(bb,v) :- AdRef(bb,_,v,_);
    AdMax(bb,v,r) :- AdR(bb,v,r), let r1: u32 = *r + 1, !AdR(bb,v,r1);
    // liveThrough (S:613-617).
    AdLT(idom,bb,v) :- LiveExit(bb,v), !AdRefBlk(bb,v), Idom(bb,idom);
    // refReachesEndOfBlock (S:620-629).
    RRE(bb,i,bb,v) :- AdMax(bb,v,r), AdRank(bb,i,v,_,r), LiveExit(bb,v);
    RRE(bbRef,i,bb,v) :- RRE(bbRef,i,idom,v), AdLT(idom,bb,v);
    // adjacentRefRead (S:644-650).
    AdjRead(bb,i1,bb,i2,v) :- AdRank(bb,i1,v,_,r1), let r2: u32 = *r1 + 1, AdRank(bb,i2,v,k.rd,r2);
    AdjRead(bb1,i1,bb2,i2,v) :- AdRank(bb2,i2,v,k.rd,k.one), Idom(bb2,idom), RRE(bb1,i1,idom,v);
    // adjacentRefPhi (S:658-664).
    AdjPhi(bb,i,input,bbPhi,v) :- AdRank(bbPhi,k.m1,v,_,k.one), Pred(bbPhi,input), RRE(bb,i,input,v);

    // ---- DataFlowIntegration<DataFlowIntegrationInput> (S:1486-1979). C++ input (SsaImpl.qll:1158-1217):
    // ssaDefHasSource none, allowFlowIntoUncertainDef any, includeWriteDefsInFlowStep any (default),
    // supportBarrierGuardsOnPhiEdges any (default), keepAllPhiInputBackEdges any. ----
    // SsaPhiExt (S:1492-1498): phi nodes and phi reads, both at index -1.
    PhiExtAt(phi,v,bb) :- PhiDefAt(phi,v,bb);
    PhiExtAt(phi,v,bb) :- SynthPhiRead(bb,v), PhiReadId(phi,v,bb);
    // getAPhiInputDef (S:1500-1507).
    GAPID(phi,bb,d) :- PhiExtAt(phi,v,bbDef), Pred(bbDef,bb), ReachesEnd(bb,d,v);
    // relevantBackEdge (S:1513-1520): `input.getImmediateDominator+() = bbPhi`, walked up the
    // dominator tree once per (input, bbPhi) edge.
    PhiIn(phi,input,bbPhi) :- GAPID(phi,input,_), PhiExtAt(phi,_,bbPhi);
    EdgeC(input,bbPhi) :- PhiIn(_,input,bbPhi);
    Up(input,bbPhi,x) :- EdgeC(input,bbPhi), Idom(input,x);
    Up(input,bbPhi,y) :- Up(input,bbPhi,x), where x != bbPhi, Idom(x,y);
    BackEdge(input,bbPhi) :- Up(input,bbPhi,bbPhi);
    RBE(phi,input) :- PhiIn(phi,input,bbPhi), BackEdge(input,bbPhi);
    RBEAny(phi) :- RBE(phi,_);
    // phiInputHasRead (S:1522-1525) through getARead (SsaImpl.qll:1172-1178).
    InstrAt(bb,i) :- Instr(bb,i,_);
    HasReadDef(d) :- SsaRead(v,d,bb,i), VarRead(bb,i,v,k.t), InstrAt(bb,i);
    PIHR(phi,input) :- GAPID(phi,input,d), HasReadDef(d);
    // guardControlledBranchTarget (S:1528-1534), getGuardEquivalentImmediateDominator (S:1536-1539).
    GCBT(bb) :- GuardEdge(g,bb), DomEdge(g,bb);
    GEID(bb,d) :- Idom(bb,d), !GCBT(bb);
    // phiInputIsGuardEquivalentWithPreviousRef (S:1549-1555): prev in GEID*(input).
    PGE(phi,input,prev) :- PIHR(phi,input), PhiExtAt(phi,v,bbPhi), AdjPhi(prev,_,input,bbPhi,v);
    GW(input,prev,input) :- PGE(_,input,prev);
    GW(input,prev,y) :- GW(input,prev,x), where x != prev, GEID(x,y);
    GReach(input,prev) :- GW(input,prev,prev);
    PIGE(phi,input) :- PGE(phi,input,prev), GReach(input,prev);
    // relevantPhiInputNode (S:1566-1604).
    RPI(phi,input) :- RBE(phi,input);
    RPI(phi,input) :- PIHR(phi,input), PhiExtAt(phi,_,bbPhi), GuardEdge(input,bbPhi);
    RPI(phi,input) :- PIHR(phi,input), !PIGE(phi,input);
    // phiStepsToPhiInput (S:1611-1620).
    PSPI(phi,phi2,input,k.t) :- PhiExtAt(phi,v,bb1), AdjPhi(bb1,k.m1,input,bb2,v), PhiExtAt(phi2,v,bb2), RPI(phi2,input);
    PSPI(phi,phi2,input,k.f) :- PhiExtAt(phi,v,bb1), AdjPhi(bb1,k.m1,input,bb2,v), PhiExtAt(phi2,v,bb2), !RPI(phi2,input);
    // phiStepsToRef (S:1627-1641).
    UDefAt(d,v,bb,i) :- UncertainDef(d), DefAt(d,v,bb,i);
    PSTR(phi,bb,i,k.t) :- PhiExtAt(phi,v,bb1), AdjRead(bb1,k.m1,bb,i,v), VarRead(bb,i,v,k.t);
    PSTR(phi,bb,i,k.f) :- PhiExtAt(phi,v,bb1), AdjRead(bb1,k.m1,bb,i,v), UDefAt(_,v,bb,i);
    // phiHasUniqNextNode (S:1648-1657): no relevant back edge and exactly one element in the
    // three counted sets, decided relationally (some element, and no two distinct ones).
    E1(phi,phi2,input) :- PSPI(phi,phi2,input,k.t);
    E1p(phi,phi2) :- E1(phi,phi2,_);
    E2(phi,phi2) :- PSPI(phi,phi2,_,k.f);
    E3(phi,bb,i,u) :- PSTR(phi,bb,i,u);
    E3b(phi,bb) :- E3(phi,bb,_,_);
    E3bi(phi,bb,i) :- E3(phi,bb,i,_);
    Any1(phi) :- E1p(phi,_);
    Any2(phi) :- E2(phi,_);
    Any3(phi) :- E3b(phi,_);
    Two(phi) :- Any1(phi), Any2(phi);
    Two(phi) :- Any1(phi), Any3(phi);
    Two(phi) :- Any2(phi), Any3(phi);
    Two(phi) :- E1p(phi,a), E1p(phi,c), where a != c;
    Two(phi) :- E1(phi,a,b), E1(phi,a,d), where b != d;
    Two(phi) :- E2(phi,a), E2(phi,c), where a != c;
    Two(phi) :- E3b(phi,a), E3b(phi,c), where a != c;
    Two(phi) :- E3bi(phi,bb,a), E3bi(phi,bb,c), where a != c;
    Two(phi) :- E3(phi,bb,i,a), E3(phi,bb,i,c), where a != c;
    Uniq(phi) :- Any1(phi), !Two(phi), !RBEAny(phi);
    Uniq(phi) :- Any2(phi), !Two(phi), !RBEAny(phi);
    Uniq(phi) :- Any3(phi), !Two(phi), !RBEAny(phi);
    // TNode keys (S:1660-1673) and their ids.
    ReadExpr(e) :- SsaRead(v,_,bb,i), VarRead(bb,i,v,k.t), Instr(bb,i,e);
    ExprKey(e,k.f) :- ReadExpr(e);
    ExprKey(e,k.t) :- ReadExpr(e);
    DefNodeKey(d) :- DefExtAt(d,_,_,_), !Uniq(d);
    InputKey(phi,input) :- RPI(phi,input);
    ExprNode(n,e,p) :- ExprKey(e,p), ExprNodeId(n,e,p);
    DefNode(n,d) :- DefNodeKey(d), DefNodeId(n,d);
    InputNode(n,phi,input) :- InputKey(phi,input), InputNodeId(n,phi,input);
    // ReadNodeImpl.readsAt (S:1749-1765).
    ReadsAtE(e,bb,i,v) :- VarRead(bb,i,v,k.t), Instr(bb,i,e), ReadExpr(e);
    ReadsAt(n,bb,i,v) :- ReadsAtE(e,bb,i,v), ExprNode(n,e,k.f);
    // flowOutOf (S:1896-1907): definition nodes, read nodes and their post-update nodes.
    FOO(n,v,bb,i,k.f) :- DefNode(n,d), DefExtAt(d,v,bb,i);
    FOO(n,v,bb,i,k.t) :- ReadsAtE(e,bb,i,v), ExprNode(n,e,_);
    // flowFromRefToNode (S:1909-1935) and flowIntoPhi (S:1937-1942).
    FFR(v,bb1,i1,n) :- AdjRead(bb1,i1,bb2,i2,v), ReadsAt(n,bb2,i2,v);
    FFR(v,bb1,i1,n) :- AdjRead(bb1,i1,bb2,i2,v), UDefAt(d2,v,bb2,i2), DefNode(n,d2);
    FFR(v,bb1,i1,n) :- AdjPhi(bb1,i1,input,bbPhi,v), PhiExtAt(phi,v,bbPhi), RPI(phi,input), InputNode(n,phi,input);
    AdjPhiNR(bbPhi,v,bb1,i1) :- AdjPhi(bb1,i1,input,bbPhi,v), PhiExtAt(phi,v,bbPhi), !RPI(phi,input);
    FFR(v,bb1,i1,n) :- FIP(_,v,bbPhi,n), AdjPhiNR(bbPhi,v,bb1,i1);
    FIP(phi,v,bbPhi,n) :- FFR(v,bbPhi,k.m1,n), PhiExtAt(phi,v,bbPhi), Uniq(phi);
    FIP(phi,v,bbPhi,n) :- PhiExtAt(phi,v,bbPhi), !Uniq(phi), DefNode(n,phi);
    // localFlowStep (S:1950-1979); TWriteDefSource is empty (ssaDefHasSource none).
    LFS(v,from,to,u) :- FOO(from,v,bb1,i1,u), FFR(v,bb1,i1,to), where from != to;
    LFS(v,from,to,k.f) :- InputNode(from,phi,_), FIP(phi,v,_,to), where from != to;
    };
    $crate::Results { relations: vec![
        ("out_varRef", 4, VarRef.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_lvMaxRank", 3, LvMax.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_firstRoCW", 3, Fr.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_liveAtEntry", 2, LiveEntry.flat_map(|r| [r.0, r.1]).collect()),
        ("out_liveAtExit", 2, LiveExit.flat_map(|r| [r.0, r.1]).collect()),
        ("out_liveAtRank", 3, LAR.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_liveAfterWrite", 3, LAW.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_inDefDF", 2, InDefDF.flat_map(|r| [r.0, r.1]).collect()),
        ("out_writeKey", 3, WriteKey.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_phiKey", 2, PhiKey.flat_map(|r| [r.0, r.1]).collect()),
        ("out_defAt", 4, DefAt.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_uncertainDef", 1, UncertainDef.map(|r| r.0).collect()),
        ("out_sdRef", 4, SdRef.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_sdMaxRank", 3, SdMax.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_sdReachesRank", 4, SDRR.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_sdLiveThrough", 3, SdLT.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_reachesEnd", 3, ReachesEnd.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_reachesReadWithin", 4, Within.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_sdReachesRead", 4, SdRead.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_ssaDefReachesRead", 4, SsaRead.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_phiHasInput", 3, PhiHasInput.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_inReadDF", 2, InReadDF.flat_map(|r| [r.0, r.1]).collect()),
        ("out_synthPhiRead", 2, SynthPhiRead.clone().flat_map(|r| [r.0, r.1]).collect()),
        // TPhiReadNode keys = synthPhiRead (S:473), in the export's (v, bb) order.
        ("out_phiReadKey", 2, SynthPhiRead.flat_map(|r| [r.1, r.0]).collect()),
        ("out_defExtAt", 4, DefExtAt.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_adRef", 4, AdRef.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_adMaxRank", 3, AdMax.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_adLiveThrough", 3, AdLT.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_refReachesEnd", 4, RRE.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_adjRefRead", 5, AdjRead.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
        ("out_adjRefPhi", 5, AdjPhi.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
        ("out_getAPhiInputDef", 3, GAPID.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_relevantBackEdge", 2, RBE.flat_map(|r| [r.0, r.1]).collect()),
        ("out_phiInputHasRead", 2, PIHR.flat_map(|r| [r.0, r.1]).collect()),
        ("out_guardBranchTarget", 1, GCBT.map(|r| r.0).collect()),
        ("out_phiInputGuardEquiv", 2, PIGE.flat_map(|r| [r.0, r.1]).collect()),
        ("out_relevantPhiInput", 2, RPI.flat_map(|r| [r.0, r.1]).collect()),
        ("out_phiStepsToPhiInput", 4, PSPI.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_phiStepsToRef", 4, PSTR.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_phiUniq", 1, Uniq.map(|r| r.0).collect()),
        ("out_exprNodeKey", 2, ExprKey.flat_map(|r| [r.0, r.1]).collect()),
        ("out_defNodeKey", 1, DefNodeKey.map(|r| r.0).collect()),
        ("out_inputNodeKey", 2, InputKey.flat_map(|r| [r.0, r.1]).collect()),
        ("out_flowOutOf", 5, FOO.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
        ("out_flowFromRefToNode", 4, FFR.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_flowIntoPhi", 4, FIP.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_localFlowStep", 4, LFS.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
    ] }
}
    };
}
