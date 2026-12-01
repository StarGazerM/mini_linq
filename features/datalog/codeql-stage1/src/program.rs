//! CodeQL data-flow Stage 1 (`DataFlowImplStage1.qll`, CLI 2.25.5 / `codeql-cli/v2.25.5`) for every
//! configuration at once: the outer `ImplStage1` predicates (source/sink/barrier filters, the
//! configuration's step relations, the post-fixpoint call edges and their field-flow branching
//! limits), the inner `Stage1` module (the `fwdFlow` / `revFlow` SCCs), `Stage1NoState` and
//! `Stage1WithState`. Every per-configuration relation has a configuration column `g`: column 0 of
//! the inputs, and in a derived relation the position that keeps it off the front of the keys its
//! lookups use (see below). Inputs are the configuration's FullStateConfigSig predicates (`Cf*`) and
//! language predicates. Rule comments cite the QL source lines (`S1:<line>`) and, in the inner
//! module, the executed RA union arm (`RA rN`, `ExceptionXssFlow::Stage1::Stage1::fwdFlow/2` in the
//! vue-core evaluator log) where CodeQL's join order is followed. Booleans are the codes `k.t` / `k.f`.
//!
//! Where `g` sits in a derived relation. A lookup's key is the atom's bound columns in declared
//! order, packed at u32 width most-significant first, and the device index splits on the top 16
//! bits of key - min (a 16-bit radix directory). With `g` (11 configurations, ~5 varying bits)
//! first, the directory resolves only `g` plus the always-zero high bits of a node id, and every
//! probe binary-searches ~2^18 rows. So `g` is declared after the first column the relation's
//! multi-column lookups and negations bind, at a position that adds no sorted order the device
//! must maintain (index, admission or relation order: FOFA keeps its (g,out) lookup g-first for
//! that reason). ReadSet, built once, takes `g` last at the cost of two extra one-time orders so
//! that all three of its lookups are g-free. Relations only scanned or looked up by `g` alone
//! keep it first. The `Results` conversion below restores CodeQL's column order (`phase2/DIRFIX.md`).

/// Instantiate the program with a compiler pipeline.
#[macro_export]
macro_rules! stage1_engine {
    ($name:ident, pipeline { $($pipeline:tt)* }) => {
pub fn $name(facts: $crate::Facts) -> $crate::Results {
    let k = facts.k;
    let (
        F, FCC, FCCS, FRS, FRP, FOFA, FIE, FIRV, VISF, FS, SSF, Sink, VRPOF1, VPAF1,
        R, R0, RCC, RS, RO, RITR, RIR, SSR, RFS, RIRS, StoreStepCand, ReadStepCand,
        TFNC, RFCNC, PMFT, RMFT, CMFTR,
        FullBarrier, StateBarrier, InBarrier, InBarrierS, OutBarrier, OutBarrierS, SourceNode,
        SinkWithState, ToNormalSink, LocalStepM, AddLocalM, AddLocalStateM, Jump, AddJumpM,
        AddJumpStateM, ReadSet, StoreU, HasReadStep, Store, LSNC1, LSSNC1, VRPONC1, FOOC, FOOCA,
        VPANC1, FICNC, FICNCA, RCE1, RCEC1, CEAP, CER, NotExp,
        FS2, WsNdType, WsNdEncl, WsArg, WsParam, WsRet, WsOut, WsCasting, WsRetKind, WsRetPos,
        WsSource, WsSink, WsNotExp, WsPMFT, WsRMFT, WsStoreStepCand, WsReadStepCand, WsCEAP,
        WsCER, WsJump, WsAddJump, WsLS1a, WsLS1b, WsIsStateStep,
    ) = cq_datalog::datalog! {
    pipeline { $($pipeline)* }
    struct CodeqlStage1;
    // ---- per-configuration inputs (g = configuration): FullStateConfigSig (DataFlowImpl.qll:28) ----
    relation Cfg(g:u32) = (facts.in_cfg);
    relation Ws(g:u32) = (facts.in_ws);
    relation CfSource(g:u32,n:u32,s:u32) = (facts.in_cfSource);
    relation CfSink2(g:u32,n:u32,s:u32) = (facts.in_cfSink2);
    relation CfSink1(g:u32,n:u32) = (facts.in_cfSink1);
    relation CfBarrier1(g:u32,n:u32) = (facts.in_cfBarrier1);
    relation CfBarrier2(g:u32,n:u32,s:u32) = (facts.in_cfBarrier2);
    relation CfBarrierIn1(g:u32,n:u32) = (facts.in_cfBarrierIn1);
    relation CfBarrierIn2(g:u32,n:u32,s:u32) = (facts.in_cfBarrierIn2);
    relation CfBarrierOut1(g:u32,n:u32) = (facts.in_cfBarrierOut1);
    relation CfBarrierOut2(g:u32,n:u32,s:u32) = (facts.in_cfBarrierOut2);
    relation CfAddStep(g:u32,a:u32,b:u32,m:u32) = (facts.in_cfAddStep);
    relation CfAddStepS(g:u32,a:u32,s1:u32,b:u32,s2:u32,m:u32) = (facts.in_cfAddStepS);
    relation CfImplicitRead(g:u32,n:u32,cs:u32) = (facts.in_cfImplicitRead);
    relation NoEqSS(g:u32,b:u32) = (facts.in_cfNoEqualSourceSinkCtx);
    relation Limit1(g:u32,b:u32) = (facts.in_cfBranchLimit1);
    relation HasSrcCtx(g:u32,b:u32) = (facts.in_hasSourceCallCtx);
    relation HasSinkCtx(g:u32,b:u32) = (facts.in_hasSinkCallCtx);
    relation UseFieldFlow(g:u32,b:u32) = (facts.in_useFieldFlow);
    // ---- configuration-independent inputs (DataFlowImplCommon.qll) ----
    relation Vpa(call:u32,p:u32,arg:u32) = (facts.sh_viableParamArgEx);
    relation Reduced(call:u32) = (facts.sh_reducedViable);
    relation ViableCtx(call:u32,ctx:u32,c:u32) = (facts.sh_viableImplInCallContextExt);
    relation ParamEncl(p:u32,c:u32) = (facts.sh_paramEnclosing);
    relation Disallowed(p:u32,o:u32) = (facts.sh_disallowed);
    relation RetPos(r:u32,pos:u32) = (facts.sh_retPos);
    relation RetKind(r:u32,kd:u32) = (facts.sh_retKind);
    relation RetEncl(r:u32,c:u32) = (facts.sh_retEnclosing);
    relation Vrpo(call:u32,pos:u32,out:u32) = (facts.sh_viableReturnPosOutEx);
    relation PosKindSome(pos:u32,o:u32) = (facts.sh_posKindSome);
    relation ReadContent(cs:u32,c:u32) = (facts.sh_readContent);
    relation Pfta(p:u32,kd:u32) = (facts.sh_paramFlowThroughAllowed);
    relation Nx(nx:u32) = (facts.sh_nx);
    relation NxNode(nx:u32,n:u32) = (facts.sh_nxNode);
    relation NxNodeOrIR(nx:u32,n:u32) = (facts.sh_nxNodeOrIR);
    relation NxIR(nx:u32,n:u32) = (facts.sh_nxIR);
    relation LfsImpl(a:u32,b:u32,m:u32) = (facts.sh_lfsImpl);
    relation ReadEx(a:u32,cs:u32,b:u32) = (facts.sh_readEx);
    relation StoreEx(a:u32,c:u32,b:u32,t1:u32,t2:u32) = (facts.sh_storeEx);
    relation JumpStep(a:u32,b:u32) = (facts.sh_jumpStep);
    relation NodeEncl(n:u32,c:u32) = (facts.sh_nodeEncl);
    relation NxEncl(nx:u32,c:u32) = (facts.sh_nxEncl);
    relation NxType(nx:u32,t:u32) = (facts.sh_nxType);
    relation ExpectsCs(nx:u32,cs:u32) = (facts.sh_expectsCs);
    relation LccRel(lcc:u32,c:u32) = (facts.sh_lccRelevant);
    relation LccUnreach(lcc:u32,nx:u32) = (facts.sh_lccUnreachable);
    relation SndScope(r:u32,q:u32) = (facts.sh_sndScope);
    relation ParamRetScope(r:u32,q:u32) = (facts.sh_paramRetScope);
    relation MayBenefit(call:u32) = (facts.sh_mayBenefit);
    relation CallEncl(call:u32,c:u32) = (facts.sh_callEncl);
    relation IsArg(nx:u32) = (facts.sh_isArg);
    relation IsParam(nx:u32) = (facts.sh_isParam);
    relation IsRet(nx:u32) = (facts.sh_isRet);
    relation IsOut(nx:u32) = (facts.sh_isOut);
    relation IsCasting(nx:u32) = (facts.sh_isCasting);
    relation PosKind(pos:u32,kd:u32) = (facts.sh_posKind);
    relation IgnoreBL(c:u32) = (facts.sh_ignoreBranchLimit);
    // ---- ImplStage1: filters and steps (S1:131-489) ----
    relation SrcAny(n:u32,g:u32);
    relation Sink2Any(n:u32,g:u32);
    relation FullBarrier(nx:u32,g:u32);
    relation StateBarrier(nx:u32,g:u32,s:u32);
    relation InBarrier(nx:u32,g:u32);
    relation InBarrierS(nx:u32,g:u32,s:u32);
    relation OutBarrier(nx:u32,g:u32);
    relation OutBarrierS(nx:u32,g:u32,s:u32);
    relation SourceNode(g:u32,nx:u32,s:u32);
    relation SinkWithState(nx:u32,g:u32,s:u32);
    relation RelevantSink(nx:u32,g:u32);
    relation ToNormalSink(g:u32,nx:u32,r:u32);
    relation LocalStepM(g:u32,a:u32,b:u32,m:u32);
    relation AddLocalM(g:u32,a:u32,b:u32,m:u32);
    relation AddLocalStateM(a:u32,g:u32,s1:u32,b:u32,s2:u32,m:u32);
    relation Jump(g:u32,a:u32,b:u32);
    relation AddJumpM(g:u32,a:u32,b:u32,m:u32);
    relation AddJumpStateM(a:u32,g:u32,s1:u32,b:u32,s2:u32,m:u32);
    relation ReadSet(a:u32,cs:u32,b:u32,g:u32);
    relation StoreU(g:u32,a:u32,c:u32,b:u32,t1:u32,t2:u32);
    relation HasReadStep(c:u32,g:u32);
    relation Store(g:u32,a:u32,c:u32,b:u32,t1:u32,t2:u32);
    // CodeQL's `project#...::store/5` copies, with the configuration-constant guards of their
    // recursive uses (`useFieldFlow()`, `not fullBarrier(node2)`) applied once, before the SCC.
    relation StoreP(a:u32,g:u32,b:u32);
    relation StoreCB(a:u32,g:u32,c:u32);
    relation StoreC(a:u32,c:u32,b:u32,g:u32);
    // Step unions, built once before the SCCs: local steps keep the call context (localFlowStepEx,
    // additionalLocalFlowStep, additionalLocalStateStep), jumps reset it (jumpStepEx1,
    // additionalJumpStep1, additionalJumpStateStep). CodeQL joins the three relations separately.
    relation EdgeL(a:u32,b:u32,g:u32);
    relation EdgeJ(a:u32,b:u32,g:u32);
    // ---- forward SCC (S1:524-694) ----
    relation F(n:u32,g:u32,cc:u32);
    relation FCC(c:u32,g:u32);
    relation FCCS(cs:u32,g:u32,c:u32);
    relation FRS(cs:u32,g:u32,n:u32,cc:u32);
    relation FRP(g:u32,pos:u32,cc:u32);
    relation FOFA(call:u32,g:u32,o:u32,out:u32);
    relation FIE(call:u32,g:u32,o:u32,cc:u32);
    relation FIRV(call:u32,g:u32,target:u32,arg:u32,p:u32);
    relation VISF(call:u32,g:u32,c:u32);
    // ---- after forward ----
    relation Fp(n:u32,g:u32);
    relation SSF(s1:u32,g:u32,s2:u32);
    relation FS(g:u32,s:u32);
    relation Sink(g:u32,n:u32,s:u32);
    relation VRPOF1(call:u32,pos:u32,out:u32,g:u32);
    relation VPAF1(call:u32,p:u32,g:u32,arg:u32);
    // ---- reverse SCC (S1:731-864) ----
    relation R(n:u32,g:u32,b:u32);
    relation R0(g:u32,n:u32,b:u32);
    relation RCC(c:u32,g:u32);
    relation RS(c:u32,g:u32,n:u32,b:u32);
    relation RO(g:u32,pos:u32);
    relation RITR(call:u32,g:u32,o:u32,arg:u32);
    relation RIR(call:u32,g:u32,o:u32,b:u32);
    // ---- after reverse ----
    relation Rp(n:u32,g:u32);
    relation SSR(s1:u32,s2:u32,g:u32);
    relation RFS(s:u32,g:u32);
    relation RIRS(g:u32,c:u32);
    relation StoreStepCand(g:u32,a:u32,c:u32,b:u32,t1:u32,t2:u32);
    relation ReadStepCand(g:u32,a:u32,c:u32,b:u32);
    relation TFNC(g:u32,n:u32);
    relation RFCNC(c:u32,g:u32,kd:u32);
    relation PMFT(g:u32,p:u32,e:u32);
    relation RMFT(g:u32,r:u32,kd:u32);
    relation CMFTR(g:u32,call:u32);
    // ---- ImplStage1 after the fixpoint (S1:1241-1453) ----
    relation LSNC1(g:u32,a:u32,b:u32,pv:u32,t:u32,lcc:u32,m:u32);
    relation LSSNC1(g:u32,a:u32,s1:u32,b:u32,s2:u32,t:u32,lcc:u32,m:u32);
    relation VRPONC1(g:u32,call:u32,pos:u32,out:u32);
    relation FOOC(g:u32,call:u32,ret:u32,kd:u32,out:u32);
    relation VPANC1(g:u32,call:u32,p:u32,arg:u32);
    relation FICNC(g:u32,call:u32,arg:u32,p:u32);
    relation RCE1(c:u32,g:u32,q:u32,call:u32,out:u32);
    relation RCEC1(c:u32,q:u32,call:u32,g:u32,out:u32,ctx:u32);
    // Integer aggregates against `fieldFlowBranchLimit()` in {1, 2} (chk_branchLimit empty):
    // `strictcount(..) <= L` becomes "fewer than L + 1 distinct values", decided relationally
    // (`*NotMin` = every value but the least of its group, `*Ge2` / `*Ge3` = at least 2 / 3).
    relation BrC(arg:u32,g:u32,c:u32);
    relation BrGe2(g:u32,arg:u32,c:u32);
    relation BrGe3(g:u32,arg:u32);
    relation BrBig(arg:u32,g:u32);
    relation JnC(p:u32,g:u32,c:u32);
    relation JnGe2(g:u32,p:u32,c:u32);
    relation JnGe3(g:u32,p:u32);
    relation JnBig(p:u32,g:u32);
    relation FICNCA(g:u32,call:u32,arg:u32,p:u32,aff:u32);
    relation SdNotMin(call:u32,g:u32,out:u32,c:u32,q:u32);
    relation SdGe2(g:u32,call:u32,out:u32);
    relation SdGe3(g:u32,call:u32,out:u32);
    relation SdBig(call:u32,g:u32,out:u32);
    relation CtxBody(g:u32,out:u32,ctx:u32,call:u32);
    relation CtxExists(out:u32,g:u32);
    relation CtxNotMin(out:u32,g:u32,ctx:u32,call:u32,c:u32,q:u32);
    relation MGe1(out:u32,g:u32);
    relation MGe2(g:u32,out:u32);
    relation MGe3(g:u32,out:u32);
    relation MBig(out:u32,g:u32);
    relation DT(out:u32,g:u32);
    relation DF(out:u32,g:u32);
    relation FOOCA(g:u32,call:u32,ret:u32,kd:u32,out:u32,aff:u32);
    relation CEAP(g:u32,call:u32,c:u32,arg:u32,p:u32,e:u32);
    relation CER(g:u32,call:u32,c:u32,ret:u32,kd:u32,out:u32,aff:u32);
    // ---- Stage1NoState (S1:1455-1502), configuration-independent ----
    relation ExpectsAny(nx:u32);
    relation NotExp(nx:u32);
    // ---- Stage1WithState (S1:1504-1729); Nd = TNodeState(node, state) is the pair (n, s) ----
    relation EdgeWs(a:u32,g:u32,b:u32);
    relation FS2(n:u32,g:u32,s:u32);
    relation WsNdType(g:u32,n:u32,s:u32,t:u32);
    relation WsNdEncl(g:u32,n:u32,s:u32,c:u32);
    relation WsArg(g:u32,n:u32,s:u32);
    relation WsParam(g:u32,n:u32,s:u32);
    relation WsRet(g:u32,n:u32,s:u32);
    relation WsOut(g:u32,n:u32,s:u32);
    relation WsCasting(g:u32,n:u32,s:u32);
    relation WsRetKind(g:u32,n:u32,s:u32,kd:u32);
    relation WsRetPos(g:u32,n:u32,s:u32,pos:u32);
    relation WsSource(g:u32,n:u32,s:u32);
    relation WsSink(g:u32,n:u32,s:u32);
    relation WsNotExp(g:u32,n:u32,s:u32);
    relation WsPMFT(g:u32,n:u32,s:u32,e:u32);
    relation WsRMFT(g:u32,n:u32,s:u32,kd:u32);
    relation WsStoreStepCand(g:u32,a:u32,s:u32,c:u32,b:u32,t1:u32,t2:u32);
    relation WsReadStepCand(g:u32,a:u32,s:u32,c:u32,b:u32);
    relation WsCEAP(g:u32,call:u32,c:u32,a:u32,s:u32,p:u32,e:u32);
    relation WsCER(g:u32,call:u32,c:u32,r:u32,s:u32,kd:u32,o:u32,aff:u32);
    relation WsJump(g:u32,a:u32,s:u32,b:u32);
    relation WsAddJump(g:u32,a:u32,s1:u32,b:u32,s2:u32,m:u32);
    relation WsLS1a(g:u32,a:u32,s:u32,b:u32,pv:u32,t:u32,lcc:u32,m:u32);
    relation WsLS1b(g:u32,a:u32,s1:u32,b:u32,s2:u32,t:u32,lcc:u32,m:u32);
    relation WsIsStateStep(g:u32,a:u32,s1:u32,b:u32,s2:u32);
    output F,FCC,FCCS,FRS,FRP,FOFA,FIE,FIRV,VISF,FS,SSF,Sink,VRPOF1,VPAF1,R,R0,RCC,RS,RO,RITR,RIR,SSR,RFS,RIRS,StoreStepCand,ReadStepCand,TFNC,RFCNC,PMFT,RMFT,CMFTR,
        FullBarrier,StateBarrier,InBarrier,InBarrierS,OutBarrier,OutBarrierS,SourceNode,SinkWithState,ToNormalSink,LocalStepM,AddLocalM,AddLocalStateM,Jump,AddJumpM,AddJumpStateM,ReadSet,StoreU,HasReadStep,Store,LSNC1,LSSNC1,VRPONC1,FOOC,FOOCA,VPANC1,FICNC,FICNCA,RCE1,RCEC1,CEAP,CER,NotExp,
        FS2,WsNdType,WsNdEncl,WsArg,WsParam,WsRet,WsOut,WsCasting,WsRetKind,WsRetPos,WsSource,WsSink,WsNotExp,WsPMFT,WsRMFT,WsStoreStepCand,WsReadStepCand,WsCEAP,WsCER,WsJump,WsAddJump,WsLS1a,WsLS1b,WsIsStateStep;

    // SourceSinkFiltering (S1:131-251) without diff or overlay information: isRelevantSource =
    // Config::isSource, isRelevantSink = Config::isSink (chk_sourceFilter / chk_sinkFilter empty).
    SrcAny(n,g) :- CfSource(g,n,_);
    Sink2Any(n,g) :- CfSink2(g,n,_);
    // inBarrier (S1:255-270), outBarrier (S1:272-293).
    InBarrier(nx,g) :- CfBarrierIn1(g,n), SrcAny(n,g), NxNode(nx,n);
    InBarrierS(nx,g,s) :- CfBarrierIn2(g,n,s), CfSource(g,n,s), NxNode(nx,n);
    OutBarrier(nx,g) :- CfBarrierOut1(g,n), Sink2Any(n,g), NxNodeOrIR(nx,n);
    OutBarrier(nx,g) :- CfBarrierOut1(g,n), CfSink1(g,n), NxNodeOrIR(nx,n);
    OutBarrierS(nx,g,s) :- CfBarrierOut2(g,n,s), CfSink2(g,n,s), NxNodeOrIR(nx,n);
    OutBarrierS(nx,g,s) :- CfBarrierOut2(g,n,s), CfSink1(g,n), NxNodeOrIR(nx,n);
    // fullBarrier (S1:296-307), stateBarrier (S1:310-321).
    FullBarrier(nx,g) :- CfBarrier1(g,n), NxNode(nx,n);
    FullBarrier(nx,g) :- CfBarrierIn1(g,n), !SrcAny(n,g), NxNode(nx,n);
    FullBarrier(nx,g) :- CfBarrierOut1(g,n), !Sink2Any(n,g), !CfSink1(g,n), NxNode(nx,n);
    StateBarrier(nx,g,s) :- CfBarrier2(g,n,s), NxNode(nx,n);
    StateBarrier(nx,g,s) :- CfBarrierIn2(g,n,s), !CfSource(g,n,s), NxNode(nx,n);
    StateBarrier(nx,g,s) :- CfBarrierOut2(g,n,s), !CfSink2(g,n,s), !CfSink1(g,n), NxNode(nx,n);
    // sourceNode (S1:324-328), sinkNodeWithState (S1:331-335), toNormalSinkNodeEx (S1:339-345);
    // `isRelevantSink(node.asNodeOrImplicitRead())` of Stage1::sinkNode (S1:714-722).
    SourceNode(g,nx,s) :- CfSource(g,n,s), NxNode(nx,n), !FullBarrier(nx,g), !StateBarrier(nx,g,s);
    SinkWithState(nx,g,s) :- CfSink2(g,n,s), NxNodeOrIR(nx,n), !FullBarrier(nx,g), !StateBarrier(nx,g,s);
    RelevantSink(nx,g) :- CfSink1(g,n), NxNodeOrIR(nx,n);
    ToNormalSink(g,nx,r) :- CfSink1(g,n), NxNodeOrIR(nx,n), NxNode(r,n);
    ToNormalSink(g,nx,r) :- Sink2Any(n,g), NxNodeOrIR(nx,n), NxNode(r,n);
    // localFlowStepEx (S1:375-378) with stepFilter (S1:349-354). The shared step relation is the
    // first atom: decomposition keeps the written order and launches one block per root tile, so a
    // configuration-first body (11 roots) ran on 11 of the GPU's 142 SMs (BOTTLENECK.md B1).
    LocalStepM(g,a,b,m) :- LfsImpl(a,b,m), Cfg(g), !OutBarrier(a,g), !InBarrier(b,g), !FullBarrier(a,g), !FullBarrier(b,g);
    // additionalLocalFlowStep (S1:383-391), additionalLocalStateStep (S1:393-404) with stateStepFilter (S1:358-364).
    AddLocalM(g,a,b,m) :- CfAddStep(g,n1,n2,m), NodeEncl(n1,c), NodeEncl(n2,c), NxNodeOrIR(a,n1), NxNode(b,n2),
        !OutBarrier(a,g), !InBarrier(b,g), !FullBarrier(a,g), !FullBarrier(b,g);
    AddLocalStateM(a,g,s1,b,s2,m) :- CfAddStepS(g,n1,s1,n2,s2,m), NodeEncl(n1,c), NodeEncl(n2,c), NxNodeOrIR(a,n1), NxNode(b,n2),
        !OutBarrier(a,g), !InBarrier(b,g), !FullBarrier(a,g), !FullBarrier(b,g),
        !OutBarrierS(a,g,s1), !InBarrierS(b,g,s2), !StateBarrier(a,g,s1), !StateBarrier(b,g,s2);
    // jumpStepEx1 (S1:409-417), additionalJumpStep1 (S1:422-431), additionalJumpStateStep (S1:433-445).
    Jump(g,a,b) :- NoEqSS(g,k.t), JumpStep(n1,n2), NxNode(a,n1), NxNode(b,n2),
        !OutBarrier(a,g), !InBarrier(b,g), !FullBarrier(a,g), !FullBarrier(b,g);
    AddJumpM(g,a,b,m) :- CfAddStep(g,n1,n2,m), NoEqSS(g,k.t), NodeEncl(n1,c1), NodeEncl(n2,c2), where c1 != c2,
        NxNodeOrIR(a,n1), NxNode(b,n2), !OutBarrier(a,g), !InBarrier(b,g), !FullBarrier(a,g), !FullBarrier(b,g);
    AddJumpStateM(a,g,s1,b,s2,m) :- CfAddStepS(g,n1,s1,n2,s2,m), NoEqSS(g,k.t), NodeEncl(n1,c1), NodeEncl(n2,c2), where c1 != c2,
        NxNodeOrIR(a,n1), NxNode(b,n2), !OutBarrier(a,g), !InBarrier(b,g), !FullBarrier(a,g), !FullBarrier(b,g),
        !OutBarrierS(a,g,s1), !InBarrierS(b,g,s2), !StateBarrier(a,g,s1), !StateBarrier(b,g,s2);
    // readSetEx (S1:448-461).
    ReadSet(a,cs,b,g) :- ReadEx(a,cs,b), Cfg(g), !OutBarrier(a,g), !InBarrier(b,g), !FullBarrier(a,g), !FullBarrier(b,g);
    ReadSet(a,cs,b,g) :- CfImplicitRead(g,n,cs), NxIR(b,n), NxNode(a,n), !FullBarrier(a,g);
    ReadSet(b,cs,b,g) :- CfImplicitRead(g,n,cs), NxIR(b,n);
    // storeUnrestricted (S1:473-478), hasReadStep (S1:481), store (S1:484-489).
    StoreU(g,a,c,b,t1,t2) :- StoreEx(a,c,b,t1,t2), Cfg(g), !OutBarrier(a,g), !InBarrier(b,g), !FullBarrier(a,g), !FullBarrier(b,g);
    HasReadStep(c,g) :- ReadSet(_,cs,_,g), ReadContent(cs,c);
    Store(g,a,c,b,t1,t2) :- StoreU(g,a,c,b,t1,t2), HasReadStep(c,g);

    // ---- inner Stage1 ----
    // fwdFlow (S1:524-567). RA r1: source, `if hasSourceCallCtx()` folded per configuration.
    F(n,g,k.t) :- SourceNode(g,n,_), HasSrcCtx(g,k.t);
    F(n,g,k.f) :- SourceNode(g,n,_), HasSrcCtx(g,k.f);
    // RA r5/r6/r11: local steps keep cc.
    EdgeL(a,b,g) :- LocalStepM(g,a,b,_);
    EdgeL(a,b,g) :- AddLocalM(g,a,b,_);
    EdgeL(a,b,g) :- AddLocalStateM(a,g,_,b,_,_);
    EdgeJ(a,b,g) :- Jump(g,a,b);
    EdgeJ(a,b,g) :- AddJumpM(g,a,b,_);
    EdgeJ(a,b,g) :- AddJumpStateM(a,g,_,b,_,_);
    F(n,g,cc) :- F(m,g,cc), EdgeL(m,n,g);
    StoreP(a,g,b) :- Store(g,a,_,b,_,_), UseFieldFlow(g,k.t);
    StoreCB(a,g,c) :- Store(g,a,c,b,_,_), UseFieldFlow(g,k.t), !FullBarrier(b,g);
    StoreC(a,c,b,g) :- Store(g,a,c,b,_,_);
    // RA r7/r8/r9: jumps reset cc.
    F(n,g,k.f) :- F(m,g,_), EdgeJ(m,n,g);
    // RA r10: store (fwdFlow delta x useFieldFlow, then project#store).
    F(n,g,cc) :- F(m,g,cc), StoreP(m,g,n);
    // RA r1/r2: read through a consumed content set.
    F(n,g,cc) :- FCCS(cs,g,_), FRS(cs,g,n,cc);
    // RA r3/r4: flow in, call-context-reduced dispatch.
    F(p,g,k.t) :- FIRV(call,g,target,arg,p), VISF(call,g,target);
    // RA r14: flow out of a callable entered without context.
    F(out,g,k.f) :- FRP(g,pos,k.f), Vrpo(call,pos,out), !FullBarrier(out,g);
    // RA r12/r13: flow through.
    F(n,g,cc) :- FOFA(call,g,kd,n), FIE(call,g,dis,cc), where kd != dis;
    // RA r15/r16/r17: flow in (fwdFlowIn S1:571-589, inlined).
    F(p,g,k.t) :- F(arg,g,k.f), Vpa(call,p,arg), !FullBarrier(p,g);
    F(p,g,k.t) :- F(arg,g,k.t), Vpa(call,p,arg), !Reduced(call), !FullBarrier(p,g);

    // fwdFlowIsEntered (S1:608-613) over the three fwdFlowIn branches.
    FIE(call,g,dis,k.f) :- F(arg,g,k.f), Vpa(call,p,arg), !FullBarrier(p,g), Disallowed(p,dis);
    FIE(call,g,dis,k.t) :- F(arg,g,k.t), Vpa(call,p,arg), !Reduced(call), !FullBarrier(p,g), Disallowed(p,dis);
    FIE(call,g,dis,k.t) :- FIRV(call,g,target,arg,p), VISF(call,g,target), Disallowed(p,dis);
    // fwdFlowInReducedViableImplInSomeCallContext (S1:616-624), stored as CodeQL's reorder_0_3_1_2.
    FIRV(call,g,target,arg,p) :- F(arg,g,k.t), Vpa(call,p,arg), Reduced(call), ParamEncl(p,target), !FullBarrier(p,g);
    // viableImplInSomeFwdFlowCallContextExt (S1:632-637).
    VISF(call,g,target) :- FIE(ctx,g,_,_), ViableCtx(call,ctx,target);
    // fwdFlowConsCand (S1:653-660), fwdFlowConsCandSet (S1:667-670).
    FCC(c,g) :- F(mid,g,_), StoreCB(mid,g,c);
    FCCS(cs,g,c) :- FCC(c,g), ReadContent(cs,c);
    // fwdFlowReadSet (S1:642-647), fwdFlowReturnPosition (S1:673-678).
    FRS(cs,g,n,cc) :- F(mid,g,cc), ReadSet(mid,cs,n,g);
    FRP(g,pos,cc) :- F(ret,g,cc), RetPos(ret,pos);
    // fwdFlowOutFromArg (S1:692-694) = fwdFlowOut(.., true) with kind.asSome().
    FOFA(call,g,o,out) :- FRP(g,pos,k.t), Vrpo(call,pos,out), !FullBarrier(out,g), PosKindSome(pos,o);

    // fwdFlow/1, flow states and sinks (S1:639, 696-722).
    Fp(n,g) :- F(n,g,_);
    SSF(s1,g,s2) :- AddLocalStateM(n1,g,s1,_,s2,_), Fp(n1,g);
    SSF(s1,g,s2) :- AddJumpStateM(n1,g,s1,_,s2,_), Fp(n1,g);
    FS(g,s) :- SourceNode(g,_,s);
    FS(g,s) :- FS(g,s0), SSF(s0,g,s);
    Sink(g,n,s) :- Fp(n,g), RelevantSink(n,g), FS(g,s);
    Sink(g,n,s) :- Fp(n,g), FS(g,s), SinkWithState(n,g,s);
    // viableReturnPosOutNodeCandFwd1 (S1:818-821), viableParamArgNodeCandFwd1 (S1:832-834).
    VRPOF1(call,pos,out,g) :- FRP(g,pos,_), Vrpo(call,pos,out);
    VPAF1(call,p,g,arg) :- F(arg,g,k.f), Vpa(call,p,arg), !FullBarrier(p,g);
    VPAF1(call,p,g,arg) :- F(arg,g,k.t), Vpa(call,p,arg), !Reduced(call), !FullBarrier(p,g);
    VPAF1(call,p,g,arg) :- FIRV(call,g,target,arg,p), VISF(call,g,target);

    // revFlow (S1:731-734) = revFlow0 (S1:737-783) restricted to fwdFlow. revFlow0's arms read only
    // revFlow and the other SCC members, so the recursion runs on revFlow directly (each arm
    // filtered by fwdFlow/1) and revFlow0 is evaluated once over the final relations below.
    R(n,g,k.t) :- Sink(g,n,_), HasSinkCtx(g,k.t), Fp(n,g);
    R(n,g,k.f) :- Sink(g,n,_), HasSinkCtx(g,k.f), Fp(n,g);
    R(n,g,b) :- R(m,g,b), EdgeL(n,m,g), Fp(n,g);
    R(n,g,k.f) :- R(m,g,_), EdgeJ(n,m,g), Fp(n,g);
    R(n,g,b) :- RS(c,g,n,b), RCC(c,g), Fp(n,g);
    R(n,g,b) :- R(m,g,b), ReadSet(n,cs,m,g), FCCS(cs,g,_), Fp(n,g);
    R(arg,g,k.f) :- R(p,g,k.f), VPAF1(_,p,g,arg), Fp(arg,g);
    R(ret,g,k.t) :- RO(g,pos), RetPos(ret,pos), Fp(ret,g);
    R(n,g,b) :- RIR(call,g,kd,b), RITR(call,g,dis,n), where kd != dis, Fp(n,g);
    // revFlowConsCand (S1:789-796), revFlowStore (S1:799-805).
    RCC(c,g) :- R(mid,g,_), ReadSet(node,cs,mid,g), Fp(node,g), FCCS(cs,g,c);
    RS(c,g,n,b) :- R(mid,g,b), StoreC(n,c,mid,g), FCC(c,g);
    // revFlowOut (S1:824-829), revFlowInToReturn (S1:844-851), revFlowIsReturned (S1:859-864).
    RO(g,pos) :- R(out,g,_), VRPOF1(_,pos,out,g);
    RITR(call,g,dis,arg) :- R(p,g,k.t), VPAF1(call,p,g,arg), Disallowed(p,dis);
    RIR(call,g,kd,b) :- R(out,g,b), FOFA(call,g,kd,out);
    // revFlow0 over the final revFlow.
    R0(g,n,k.t) :- Sink(g,n,_), HasSinkCtx(g,k.t);
    R0(g,n,k.f) :- Sink(g,n,_), HasSinkCtx(g,k.f);
    R0(g,n,b) :- R(m,g,b), EdgeL(n,m,g);
    R0(g,n,k.f) :- R(m,g,_), EdgeJ(n,m,g);
    R0(g,n,b) :- RS(c,g,n,b), RCC(c,g);
    R0(g,n,b) :- R(m,g,b), ReadSet(n,cs,m,g), FCCS(cs,g,_);
    R0(g,arg,k.f) :- R(p,g,k.f), VPAF1(_,p,g,arg);
    R0(g,ret,k.t) :- RO(g,pos), RetPos(ret,pos);
    R0(g,n,b) :- RIR(call,g,kd,b), RITR(call,g,dis,n), where kd != dis;

    // After the reverse fixpoint (S1:866-960).
    Rp(n,g) :- R(n,g,_);
    SSR(s1,s2,g) :- AddLocalStateM(n1,g,s1,n2,s2,_), Rp(n1,g), Rp(n2,g), FS(g,s1), FS(g,s2);
    SSR(s1,s2,g) :- AddJumpStateM(n1,g,s1,n2,s2,_), Rp(n1,g), Rp(n2,g), FS(g,s1), FS(g,s2);
    RFS(s,g) :- Sink(g,n,s), Rp(n,g), FS(g,s);
    RFS(s,g) :- RFS(s0,g), SSR(s,s0,g);
    RIRS(g,c) :- RCC(c,g), RS(c,g,_,_);
    StoreStepCand(g,a,c,b,t1,t2) :- RIRS(g,c), Store(g,a,c,b,t1,t2), Rp(b,g);
    ReadStepCand(g,a,c,b) :- RIRS(g,c), ReadContent(cs,c), ReadSet(a,cs,b,g), Rp(b,g);
    TFNC(g,n) :- R(n,g,k.t), F(n,g,k.t), !InBarrier(n,g), !OutBarrier(n,g);
    RFCNC(c,g,kd) :- TFNC(g,r), RetEncl(r,c), RetKind(r,kd);
    PMFT(g,p,k.t) :- TFNC(g,p), ParamEncl(p,c), RFCNC(c,g,kd), Pfta(p,kd);
    PMFT(g,p,k.f) :- TFNC(g,p), ParamEncl(p,c), RFCNC(c,g,kd), Pfta(p,kd);
    RMFT(g,r,kd) :- TFNC(g,r), RetKind(r,kd);
    CMFTR(g,call) :- RIR(call,g,kd,b), RITR(call,g,dis,arg), R(arg,g,b), where kd != dis;

    // ---- ImplStage1 after the fixpoint ----
    // localStepNodeCand1 (S1:1242-1259), localStateStepNodeCand1 (S1:1262-1273).
    LSNC1(g,a,b,k.t,t,lcc,m) :- LocalStepM(g,a,b,m), Rp(a,g), Rp(b,g), NxType(a,t), NxEncl(a,c), LccRel(lcc,c),
        !LccUnreach(lcc,a), !LccUnreach(lcc,b);
    LSNC1(g,a,b,k.f,t,lcc,m) :- AddLocalM(g,a,b,m), Rp(a,g), Rp(b,g), NxType(b,t), NxEncl(a,c), LccRel(lcc,c),
        !LccUnreach(lcc,a), !LccUnreach(lcc,b);
    LSSNC1(g,a,s1,b,s2,t,lcc,m) :- AddLocalStateM(a,g,s1,b,s2,m), Rp(a,g), Rp(b,g), NxType(b,t), NxEncl(a,c),
        LccRel(lcc,c), !LccUnreach(lcc,a), !LccUnreach(lcc,b);
    // viableReturnPosOutNodeCand1 (S1:1276-1279), flowOutOfCallNodeCand1/4 (S1:1287-1298).
    VRPONC1(g,call,pos,out) :- VRPOF1(call,pos,out,g), Rp(out,g);
    FOOC(g,call,ret,kd,out) :- VRPONC1(g,call,pos,out), RetPos(ret,pos), PosKind(pos,kd), Rp(ret,g),
        !OutBarrier(ret,g), !InBarrier(out,g);
    // viableParamArgNodeCand1 (S1:1301-1304), flowIntoCallNodeCand1/3 (S1:1311-1316).
    VPANC1(g,call,p,arg) :- VPAF1(call,p,g,arg), Rp(arg,g);
    FICNC(g,call,arg,p) :- VPANC1(g,call,p,arg), Rp(p,g), !OutBarrier(arg,g), !InBarrier(p,g);
    // returnCallEdge1 (S1:1330-1339), returnCallEdgeInCtx1 (S1:1347-1352).
    RCE1(c,g,q,call,out) :- FOOC(g,call,ret,_,out), RetEncl(ret,c), SndScope(ret,q);
    RCE1(c,g,q,call,out) :- FOOC(g,call,ret,_,out), RetEncl(ret,c), ParamRetScope(ret,q);
    RCEC1(c,q,call,g,out,ctx) :- RCE1(c,g,q,call,out), ViableCtx(call,ctx,c);
    // branch (S1:1385-1393), join (S1:1401-1409): strictcount of distinct callables (+ 0: no
    // getAdditionalFlowIntoCallNodeTerm, chk_additionalTerm empty).
    BrC(arg,g,c) :- FICNC(g,_,arg,p), NxEncl(p,c);
    BrGe2(g,arg,c) :- BrC(arg,g,c), BrC(arg,g,c0), where c0 < c;
    BrGe3(g,arg) :- BrGe2(g,arg,c), BrGe2(g,arg,c0), where c0 < c;
    BrBig(arg,g) :- Limit1(g,k.t), BrGe2(g,arg,_);
    BrBig(arg,g) :- Limit1(g,k.f), BrGe3(g,arg);
    JnC(p,g,c) :- FICNC(g,_,n,p), NxEncl(n,c);
    JnGe2(g,p,c) :- JnC(p,g,c), JnC(p,g,c0), where c0 < c;
    JnGe3(g,p) :- JnGe2(g,p,c), JnGe2(g,p,c0), where c0 < c;
    JnBig(p,g) :- Limit1(g,k.t), JnGe2(g,p,_);
    JnBig(p,g) :- Limit1(g,k.f), JnGe3(g,p);
    // flowIntoCallNodeCand1/4 (S1:1440-1453): allowsFieldFlow iff min(branch, join) <= limit or
    // ignoreFieldFlowBranchLimit(p's callable).
    FICNCA(g,call,arg,p,k.t) :- FICNC(g,call,arg,p), !BrBig(arg,g);
    FICNCA(g,call,arg,p,k.t) :- FICNC(g,call,arg,p), !JnBig(p,g);
    FICNCA(g,call,arg,p,k.t) :- FICNC(g,call,arg,p), NxEncl(p,c), IgnoreBL(c);
    FICNCA(g,call,arg,p,k.f) :- FICNC(g,call,arg,p), BrBig(arg,g), JnBig(p,g), NxEncl(p,c), !IgnoreBL(c);
    // simpleDispatchFanoutOnReturn (S1:1341-1344): strictcount of distinct (callable, scope).
    SdNotMin(call,g,out,c,q) :- RCE1(c,g,q,call,out), RCE1(c0,g,_,call,out), where c0 < c;
    SdNotMin(call,g,out,c,q) :- RCE1(c,g,q,call,out), RCE1(c,g,q0,call,out), where q0 < q;
    SdGe2(g,call,out) :- SdNotMin(call,g,out,_,_);
    SdGe3(g,call,out) :- SdNotMin(call,g,out,c,_), SdNotMin(call,g,out,c0,_), where c0 < c;
    SdGe3(g,call,out) :- SdNotMin(call,g,out,c,q), SdNotMin(call,g,out,c,q0), where q0 < q;
    SdBig(call,g,out) :- Limit1(g,k.t), SdGe2(g,call,out);
    SdBig(call,g,out) :- Limit1(g,k.f), SdGe3(g,call,out);
    // ctxDispatchFanoutOnReturn/2 (S1:1354-1366): one count per (call, ctx) satisfying the body;
    // ctxDispatchFanoutOnReturn/1 (S1:1368-1370) is their max M, compared with 0 and the limit.
    CtxBody(g,out,ctx,call) :- SdGe2(g,call,out), !R(out,g,k.f), CallEncl(call,c), RCE1(c,g,_,ctx,_), MayBenefit(call);
    CtxExists(out,g) :- CtxBody(g,out,_,_);
    CtxNotMin(out,g,ctx,call,c,q) :- RCEC1(c,q,call,g,out,ctx), RCEC1(c0,_,call,g,out,ctx), where c0 < c;
    CtxNotMin(out,g,ctx,call,c,q) :- RCEC1(c,q,call,g,out,ctx), RCEC1(c,q0,call,g,out,ctx), where q0 < q;
    MGe1(out,g) :- CtxBody(g,out,ctx,call), RCEC1(_,_,call,g,out,ctx);
    MGe2(g,out) :- CtxBody(g,out,ctx,call), CtxNotMin(out,g,ctx,call,_,_);
    MGe3(g,out) :- CtxBody(g,out,ctx,call), CtxNotMin(out,g,ctx,call,c,_), CtxNotMin(out,g,ctx,call,c0,_), where c0 < c;
    MGe3(g,out) :- CtxBody(g,out,ctx,call), CtxNotMin(out,g,ctx,call,c,q), CtxNotMin(out,g,ctx,call,c,q0), where q0 < q;
    MBig(out,g) :- Limit1(g,k.t), MGe2(g,out);
    MBig(out,g) :- Limit1(g,k.f), MGe3(g,out);
    // dispatchFanoutOnReturn (S1:1372-1377): some value j in (0, limit] (DT) / above the limit (DF).
    DT(out,g) :- CtxExists(out,g), MGe1(out,g), !MBig(out,g);
    DT(out,g) :- RCE1(_,g,_,call,out), !CtxExists(out,g), !SdBig(call,g,out);
    DF(out,g) :- MBig(out,g);
    DF(out,g) :- RCE1(_,g,_,call,out), !CtxExists(out,g), SdBig(call,g,out);
    // flowOutOfCallNodeCand1/5 (S1:1419-1432).
    FOOCA(g,call,ret,kd,out,k.t) :- FOOC(g,call,ret,kd,out), DT(out,g);
    FOOCA(g,call,ret,kd,out,k.t) :- FOOC(g,call,ret,kd,out), DF(out,g), RetEncl(ret,c), IgnoreBL(c);
    FOOCA(g,call,ret,kd,out,k.f) :- FOOC(g,call,ret,kd,out), DF(out,g), RetEncl(ret,c), !IgnoreBL(c);
    // Stage1::callEdgeArgParam (S1:962-974), Stage1::callEdgeReturn (S1:976-982).
    CEAP(g,call,c,arg,p,k.t) :- FICNCA(g,call,arg,p,_), ParamEncl(p,c);
    CEAP(g,call,c,arg,p,k.f) :- FICNCA(g,call,arg,p,k.t), ParamEncl(p,c);
    CER(g,call,c,ret,kd,out,aff) :- FOOCA(g,call,ret,kd,out,aff), RetEncl(ret,c);

    // Stage1NoState::notExpectsContent (S1:1477-1478).
    ExpectsAny(nx) :- ExpectsCs(nx,_);
    NotExp(nx) :- Nx(nx), !ExpectsAny(nx);

    // Stage1WithState::flowState (S1:1505-1528); its same-state steps as one union.
    EdgeWs(a,g,b) :- Ws(g), LocalStepM(g,a,b,_);
    EdgeWs(a,g,b) :- Ws(g), AddLocalM(g,a,b,_);
    EdgeWs(a,g,b) :- Ws(g), Jump(g,a,b);
    EdgeWs(a,g,b) :- Ws(g), AddJumpM(g,a,b,_);
    EdgeWs(a,g,b) :- Ws(g), Store(g,a,_,b,_,_);
    EdgeWs(a,g,b) :- Ws(g), ReadSet(a,_,b,g);
    EdgeWs(a,g,b) :- Ws(g), FICNC(g,_,a,b);
    EdgeWs(a,g,b) :- Ws(g), FOOC(g,_,a,_,b);
    FS2(n,g,s) :- Ws(g), SourceNode(g,n,s), Rp(n,g), RFS(s,g), !StateBarrier(n,g,s);
    FS2(n,g,s) :- FS2(m,g,s0), AddLocalStateM(m,g,s0,n,s,_), Rp(n,g), RFS(s,g), !StateBarrier(n,g,s);
    FS2(n,g,s) :- FS2(m,g,s0), AddJumpStateM(m,g,s0,n,s,_), Rp(n,g), RFS(s,g), !StateBarrier(n,g,s);
    FS2(n,g,s) :- FS2(m,g,s), EdgeWs(m,g,n), Rp(n,g), RFS(s,g), !StateBarrier(n,g,s);
    // Nd members and subclasses (S1:1532-1572).
    WsNdType(g,n,s,t) :- FS2(n,g,s), NxType(n,t);
    WsNdEncl(g,n,s,c) :- FS2(n,g,s), NxEncl(n,c);
    WsArg(g,n,s) :- FS2(n,g,s), IsArg(n);
    WsParam(g,n,s) :- FS2(n,g,s), IsParam(n);
    WsRet(g,n,s) :- FS2(n,g,s), IsRet(n);
    WsOut(g,n,s) :- FS2(n,g,s), IsOut(n);
    WsCasting(g,n,s) :- FS2(n,g,s), IsCasting(n);
    WsRetKind(g,n,s,kd) :- FS2(n,g,s), RetKind(n,kd);
    WsRetPos(g,n,s,pos) :- FS2(n,g,s), RetPos(n,pos);
    // sourceNode, sinkNode, notExpectsContent, parameter/returnMayFlowThrough (S1:1581-1674);
    // Stage1WithState::revFlow/1 (S1:1593) equals flowState, which implies Stage1::revFlow.
    WsSource(g,n,s) :- SourceNode(g,n,s), FS2(n,g,s);
    WsSink(g,n,s) :- Sink(g,n,s), FS2(n,g,s);
    WsNotExp(g,n,s) :- FS2(n,g,s), NotExp(n);
    WsPMFT(g,n,s,e) :- PMFT(g,n,e), FS2(n,g,s), IsParam(n);
    WsRMFT(g,n,s,kd) :- RMFT(g,n,kd), FS2(n,g,s), IsRet(n);
    // storeStepCand, readStepCand, callEdgeArgParam, callEdgeReturn, jumpStepEx (S1:1609-1684):
    // both ends in the same state, with the state's in/out barriers.
    WsStoreStepCand(g,a,s,c,b,t1,t2) :- StoreStepCand(g,a,c,b,t1,t2), FS2(a,g,s), FS2(b,g,s), !OutBarrierS(a,g,s), !InBarrierS(b,g,s);
    WsReadStepCand(g,a,s,c,b) :- ReadStepCand(g,a,c,b), FS2(a,g,s), FS2(b,g,s), !OutBarrierS(a,g,s), !InBarrierS(b,g,s);
    WsCEAP(g,call,c,a,s,p,e) :- CEAP(g,call,c,a,p,e), FS2(a,g,s), FS2(p,g,s), !OutBarrierS(a,g,s), !InBarrierS(p,g,s);
    WsCER(g,call,c,r,s,kd,o,aff) :- CER(g,call,c,r,kd,o,aff), FS2(r,g,s), FS2(o,g,s), !OutBarrierS(r,g,s), !InBarrierS(o,g,s);
    WsJump(g,a,s,b) :- Jump(g,a,b), FS2(a,g,s), FS2(b,g,s), !OutBarrierS(a,g,s), !InBarrierS(b,g,s);
    // additionalJumpStep (S1:1686-1700).
    WsAddJump(g,a,s,b,s,m) :- AddJumpM(g,a,b,m), FS2(a,g,s), FS2(b,g,s), !OutBarrierS(a,g,s), !InBarrierS(b,g,s);
    WsAddJump(g,a,s1,b,s2,m) :- AddJumpStateM(a,g,s1,b,s2,m), FS2(a,g,s1), FS2(b,g,s2);
    // localStep1 (S1:1703-1720) as its two arms, isStateStep (S1:1722-1729).
    WsLS1a(g,a,s,b,pv,t,lcc,m) :- LSNC1(g,a,b,pv,t,lcc,m), FS2(a,g,s), FS2(b,g,s), !OutBarrierS(a,g,s), !InBarrierS(b,g,s);
    WsLS1b(g,a,s1,b,s2,t,lcc,m) :- LSSNC1(g,a,s1,b,s2,t,lcc,m), FS2(a,g,s1), FS2(b,g,s2);
    WsIsStateStep(g,a,s1,b,s2) :- LSSNC1(g,a,s1,b,s2,_,_,_), where s1 != s2, FS2(a,g,s1), FS2(b,g,s2);
    };
    let ls1: Vec<u32> = WsLS1a.flat_map(|r| [r.0, r.1, r.2, r.3, r.2, r.4, r.5, r.6, r.7])
        .chain(WsLS1b.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, k.f, r.5, r.6, r.7])).collect();
    $crate::Results { relations: vec![
        ("out_fwdFlow", 3, F.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_fwdFlowConsCand", 2, FCC.flat_map(|r| [r.1, r.0]).collect()),
        ("out_fwdFlowConsCandSet", 3, FCCS.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_fwdFlowReadSet", 4, FRS.flat_map(|r| [r.1, r.0, r.2, r.3]).collect()),
        ("out_fwdFlowReturnPosition", 3, FRP.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_fwdFlowOutFromArg", 4, FOFA.flat_map(|r| [r.1, r.0, r.2, r.3]).collect()),
        ("out_fwdFlowIsEntered", 4, FIE.flat_map(|r| [r.1, r.0, r.2, r.3]).collect()),
        // export order (call, arg, p, target)
        ("out_fwdFlowInReduced", 5, FIRV.flat_map(|r| [r.1, r.0, r.3, r.4, r.2]).collect()),
        ("out_viableImplInSomeFwdFlowCallContextExt", 3, VISF.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_fwdFlowState", 2, FS.flat_map(|r| [r.0, r.1]).collect()),
        ("out_stateStepFwd", 3, SSF.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_sinkNode", 3, Sink.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_viableReturnPosOutNodeCandFwd1", 4, VRPOF1.flat_map(|r| [r.3, r.0, r.1, r.2]).collect()),
        ("out_viableParamArgNodeCandFwd1", 4, VPAF1.flat_map(|r| [r.2, r.0, r.1, r.3]).collect()),
        ("out_revFlow", 3, R.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_revFlow0", 3, R0.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_revFlowConsCand", 2, RCC.flat_map(|r| [r.1, r.0]).collect()),
        ("out_revFlowStore", 4, RS.flat_map(|r| [r.1, r.0, r.2, r.3]).collect()),
        ("out_revFlowOut", 2, RO.flat_map(|r| [r.0, r.1]).collect()),
        ("out_revFlowInToReturn", 4, RITR.flat_map(|r| [r.1, r.0, r.2, r.3]).collect()),
        ("out_revFlowIsReturned", 4, RIR.flat_map(|r| [r.1, r.0, r.2, r.3]).collect()),
        ("out_stateStepRev", 3, SSR.flat_map(|r| [r.2, r.0, r.1]).collect()),
        ("out_revFlowState", 2, RFS.flat_map(|r| [r.1, r.0]).collect()),
        ("out_revFlowIsReadAndStored", 2, RIRS.flat_map(|r| [r.0, r.1]).collect()),
        ("out_storeStepCand", 6, StoreStepCand.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_readStepCand", 4, ReadStepCand.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_throughFlowNodeCand", 2, TFNC.flat_map(|r| [r.0, r.1]).collect()),
        ("out_returnFlowCallableNodeCand", 3, RFCNC.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_parameterMayFlowThrough", 3, PMFT.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_returnMayFlowThrough", 3, RMFT.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_callMayFlowThroughRev", 2, CMFTR.flat_map(|r| [r.0, r.1]).collect()),
        ("out_fullBarrier", 2, FullBarrier.flat_map(|r| [r.1, r.0]).collect()),
        ("out_stateBarrier", 3, StateBarrier.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_inBarrier", 2, InBarrier.flat_map(|r| [r.1, r.0]).collect()),
        ("out_inBarrierS", 3, InBarrierS.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_outBarrier", 2, OutBarrier.flat_map(|r| [r.1, r.0]).collect()),
        ("out_outBarrierS", 3, OutBarrierS.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_sourceNode", 3, SourceNode.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_sinkNodeWithState", 3, SinkWithState.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_toNormalSinkNodeEx", 3, ToNormalSink.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_localFlowStepEx", 4, LocalStepM.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_additionalLocalFlowStep", 4, AddLocalM.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_additionalLocalStateStep", 6, AddLocalStateM.flat_map(|r| [r.1, r.0, r.2, r.3, r.4, r.5]).collect()),
        ("out_jumpStepEx1", 3, Jump.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_additionalJumpStep1", 4, AddJumpM.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_additionalJumpStateStep", 6, AddJumpStateM.flat_map(|r| [r.1, r.0, r.2, r.3, r.4, r.5]).collect()),
        ("out_readSetEx", 4, ReadSet.flat_map(|r| [r.3, r.0, r.1, r.2]).collect()),
        ("out_storeUnrestricted", 6, StoreU.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_hasReadStep", 2, HasReadStep.flat_map(|r| [r.1, r.0]).collect()),
        ("out_store", 6, Store.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_localStepNodeCand1", 7, LSNC1.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5, r.6]).collect()),
        ("out_localStateStepNodeCand1", 8, LSSNC1.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7]).collect()),
        ("out_viableReturnPosOutNodeCand1", 4, VRPONC1.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_flowOutOfCallNodeCand1", 5, FOOC.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
        ("out_flowOutOfCallNodeCand1Aff", 6, FOOCA.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_viableParamArgNodeCand1", 4, VPANC1.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_flowIntoCallNodeCand1", 4, FICNC.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_flowIntoCallNodeCand1Aff", 5, FICNCA.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
        ("out_returnCallEdge1", 5, RCE1.flat_map(|r| [r.1, r.0, r.2, r.3, r.4]).collect()),
        ("out_returnCallEdgeInCtx1", 6, RCEC1.flat_map(|r| [r.3, r.0, r.1, r.2, r.4, r.5]).collect()),
        ("out_callEdgeArgParam", 6, CEAP.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_callEdgeReturn", 7, CER.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5, r.6]).collect()),
        ("out_notExpectsContent", 1, NotExp.map(|r| r.0).collect()),
        ("out_wsFlowState", 3, FS2.clone().flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_wsNdType", 4, WsNdType.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_wsNdEncl", 4, WsNdEncl.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_wsArgNd", 3, WsArg.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_wsParamNd", 3, WsParam.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_wsRetNd", 3, WsRet.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_wsOutNd", 3, WsOut.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_wsCastingNd", 3, WsCasting.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_wsRetNdKind", 4, WsRetKind.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_wsRetNdPos", 4, WsRetPos.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        // Stage1WithState::revFlow/1 = flowState (S1:1593 over Nd = TNodeState, S1:1505-1506).
        ("out_wsRevFlow", 3, FS2.flat_map(|r| [r.1, r.0, r.2]).collect()),
        ("out_wsSourceNode", 3, WsSource.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_wsSinkNode", 3, WsSink.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_wsNotExpectsContent", 3, WsNotExp.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_wsParameterMayFlowThrough", 4, WsPMFT.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_wsReturnMayFlowThrough", 4, WsRMFT.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_wsStoreStepCand", 8, WsStoreStepCand.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.2, r.5, r.6]).collect()),
        ("out_wsReadStepCand", 6, WsReadStepCand.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.2]).collect()),
        ("out_wsCallEdgeArgParam", 8, WsCEAP.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5, r.4, r.6]).collect()),
        ("out_wsCallEdgeReturn", 9, WsCER.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.4, r.7]).collect()),
        ("out_wsJumpStepEx", 5, WsJump.flat_map(|r| [r.0, r.1, r.2, r.3, r.2]).collect()),
        ("out_wsAdditionalJumpStep", 6, WsAddJump.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_wsLocalStep1", 9, ls1),
        ("out_wsIsStateStep", 5, WsIsStateStep.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
    ] }
}
    };
}
