//! CodeQL data-flow Stage 1 (`DataFlowImplStage1.qll`, CLI 2.25.5 / `codeql-cli/v2.25.5`) for every
//! configuration at once: the outer `ImplStage1` predicates (source/sink/barrier filters, the
//! configuration's step relations, the post-fixpoint call edges and their field-flow branching
//! limits), the inner `Stage1` module (the `fwdFlow` / `revFlow` SCCs), `Stage1NoState` and
//! `Stage1WithState`. Column 0 of every per-configuration relation is the configuration. Inputs
//! are the configuration's FullStateConfigSig predicates (`Cf*`) and language predicates. Rule
//! comments cite the QL source lines (`S1:<line>`) and, in the inner module, the executed RA
//! union arm (`RA rN`, `ExceptionXssFlow::Stage1::Stage1::fwdFlow/2` in the vue-core evaluator log)
//! where CodeQL's join order is followed. Booleans are the codes `k.t` / `k.f`.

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
    relation SrcAny(g:u32,n:u32);
    relation Sink2Any(g:u32,n:u32);
    relation FullBarrier(g:u32,nx:u32);
    relation StateBarrier(g:u32,nx:u32,s:u32);
    relation InBarrier(g:u32,nx:u32);
    relation InBarrierS(g:u32,nx:u32,s:u32);
    relation OutBarrier(g:u32,nx:u32);
    relation OutBarrierS(g:u32,nx:u32,s:u32);
    relation SourceNode(g:u32,nx:u32,s:u32);
    relation SinkWithState(g:u32,nx:u32,s:u32);
    relation RelevantSink(g:u32,nx:u32);
    relation ToNormalSink(g:u32,nx:u32,r:u32);
    relation LocalStepM(g:u32,a:u32,b:u32,m:u32);
    relation AddLocalM(g:u32,a:u32,b:u32,m:u32);
    relation AddLocalStateM(g:u32,a:u32,s1:u32,b:u32,s2:u32,m:u32);
    relation Jump(g:u32,a:u32,b:u32);
    relation AddJumpM(g:u32,a:u32,b:u32,m:u32);
    relation AddJumpStateM(g:u32,a:u32,s1:u32,b:u32,s2:u32,m:u32);
    relation ReadSet(g:u32,a:u32,cs:u32,b:u32);
    relation StoreU(g:u32,a:u32,c:u32,b:u32,t1:u32,t2:u32);
    relation HasReadStep(g:u32,c:u32);
    relation Store(g:u32,a:u32,c:u32,b:u32,t1:u32,t2:u32);
    // CodeQL's `project#...::store/5` copies, with the configuration-constant guards of their
    // recursive uses (`useFieldFlow()`, `not fullBarrier(node2)`) applied once, before the SCC.
    relation StoreP(g:u32,a:u32,b:u32);
    relation StoreCB(g:u32,a:u32,c:u32);
    relation StoreC(g:u32,a:u32,c:u32,b:u32);
    // Step unions, built once before the SCCs: local steps keep the call context (localFlowStepEx,
    // additionalLocalFlowStep, additionalLocalStateStep), jumps reset it (jumpStepEx1,
    // additionalJumpStep1, additionalJumpStateStep). CodeQL joins the three relations separately.
    relation EdgeL(g:u32,a:u32,b:u32);
    relation EdgeJ(g:u32,a:u32,b:u32);
    // ---- forward SCC (S1:524-694) ----
    relation F(g:u32,n:u32,cc:u32);
    relation FCC(g:u32,c:u32);
    relation FCCS(g:u32,cs:u32,c:u32);
    relation FRS(g:u32,cs:u32,n:u32,cc:u32);
    relation FRP(g:u32,pos:u32,cc:u32);
    relation FOFA(g:u32,call:u32,o:u32,out:u32);
    relation FIE(g:u32,call:u32,o:u32,cc:u32);
    relation FIRV(g:u32,call:u32,target:u32,arg:u32,p:u32);
    relation VISF(g:u32,call:u32,c:u32);
    // ---- after forward ----
    relation Fp(g:u32,n:u32);
    relation SSF(g:u32,s1:u32,s2:u32);
    relation FS(g:u32,s:u32);
    relation Sink(g:u32,n:u32,s:u32);
    relation VRPOF1(g:u32,call:u32,pos:u32,out:u32);
    relation VPAF1(g:u32,call:u32,p:u32,arg:u32);
    // ---- reverse SCC (S1:731-864) ----
    relation R(g:u32,n:u32,b:u32);
    relation R0(g:u32,n:u32,b:u32);
    relation RCC(g:u32,c:u32);
    relation RS(g:u32,c:u32,n:u32,b:u32);
    relation RO(g:u32,pos:u32);
    relation RITR(g:u32,call:u32,o:u32,arg:u32);
    relation RIR(g:u32,call:u32,o:u32,b:u32);
    // ---- after reverse ----
    relation Rp(g:u32,n:u32);
    relation SSR(g:u32,s1:u32,s2:u32);
    relation RFS(g:u32,s:u32);
    relation RIRS(g:u32,c:u32);
    relation StoreStepCand(g:u32,a:u32,c:u32,b:u32,t1:u32,t2:u32);
    relation ReadStepCand(g:u32,a:u32,c:u32,b:u32);
    relation TFNC(g:u32,n:u32);
    relation RFCNC(g:u32,c:u32,kd:u32);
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
    relation RCE1(g:u32,c:u32,q:u32,call:u32,out:u32);
    relation RCEC1(g:u32,c:u32,q:u32,call:u32,out:u32,ctx:u32);
    // Integer aggregates against `fieldFlowBranchLimit()` in {1, 2} (chk_branchLimit empty):
    // `strictcount(..) <= L` becomes "fewer than L + 1 distinct values", decided relationally
    // (`*NotMin` = every value but the least of its group, `*Ge2` / `*Ge3` = at least 2 / 3).
    relation BrC(g:u32,arg:u32,c:u32);
    relation BrGe2(g:u32,arg:u32,c:u32);
    relation BrGe3(g:u32,arg:u32);
    relation BrBig(g:u32,arg:u32);
    relation JnC(g:u32,p:u32,c:u32);
    relation JnGe2(g:u32,p:u32,c:u32);
    relation JnGe3(g:u32,p:u32);
    relation JnBig(g:u32,p:u32);
    relation FICNCA(g:u32,call:u32,arg:u32,p:u32,aff:u32);
    relation SdNotMin(g:u32,call:u32,out:u32,c:u32,q:u32);
    relation SdGe2(g:u32,call:u32,out:u32);
    relation SdGe3(g:u32,call:u32,out:u32);
    relation SdBig(g:u32,call:u32,out:u32);
    relation CtxBody(g:u32,out:u32,ctx:u32,call:u32);
    relation CtxExists(g:u32,out:u32);
    relation CtxNotMin(g:u32,out:u32,ctx:u32,call:u32,c:u32,q:u32);
    relation MGe1(g:u32,out:u32);
    relation MGe2(g:u32,out:u32);
    relation MGe3(g:u32,out:u32);
    relation MBig(g:u32,out:u32);
    relation DT(g:u32,out:u32);
    relation DF(g:u32,out:u32);
    relation FOOCA(g:u32,call:u32,ret:u32,kd:u32,out:u32,aff:u32);
    relation CEAP(g:u32,call:u32,c:u32,arg:u32,p:u32,e:u32);
    relation CER(g:u32,call:u32,c:u32,ret:u32,kd:u32,out:u32,aff:u32);
    // ---- Stage1NoState (S1:1455-1502), configuration-independent ----
    relation ExpectsAny(nx:u32);
    relation NotExp(nx:u32);
    // ---- Stage1WithState (S1:1504-1729); Nd = TNodeState(node, state) is the pair (n, s) ----
    relation EdgeWs(g:u32,a:u32,b:u32);
    relation FS2(g:u32,n:u32,s:u32);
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
    SrcAny(g,n) :- CfSource(g,n,_);
    Sink2Any(g,n) :- CfSink2(g,n,_);
    // inBarrier (S1:255-270), outBarrier (S1:272-293).
    InBarrier(g,nx) :- CfBarrierIn1(g,n), SrcAny(g,n), NxNode(nx,n);
    InBarrierS(g,nx,s) :- CfBarrierIn2(g,n,s), CfSource(g,n,s), NxNode(nx,n);
    OutBarrier(g,nx) :- CfBarrierOut1(g,n), Sink2Any(g,n), NxNodeOrIR(nx,n);
    OutBarrier(g,nx) :- CfBarrierOut1(g,n), CfSink1(g,n), NxNodeOrIR(nx,n);
    OutBarrierS(g,nx,s) :- CfBarrierOut2(g,n,s), CfSink2(g,n,s), NxNodeOrIR(nx,n);
    OutBarrierS(g,nx,s) :- CfBarrierOut2(g,n,s), CfSink1(g,n), NxNodeOrIR(nx,n);
    // fullBarrier (S1:296-307), stateBarrier (S1:310-321).
    FullBarrier(g,nx) :- CfBarrier1(g,n), NxNode(nx,n);
    FullBarrier(g,nx) :- CfBarrierIn1(g,n), !SrcAny(g,n), NxNode(nx,n);
    FullBarrier(g,nx) :- CfBarrierOut1(g,n), !Sink2Any(g,n), !CfSink1(g,n), NxNode(nx,n);
    StateBarrier(g,nx,s) :- CfBarrier2(g,n,s), NxNode(nx,n);
    StateBarrier(g,nx,s) :- CfBarrierIn2(g,n,s), !CfSource(g,n,s), NxNode(nx,n);
    StateBarrier(g,nx,s) :- CfBarrierOut2(g,n,s), !CfSink2(g,n,s), !CfSink1(g,n), NxNode(nx,n);
    // sourceNode (S1:324-328), sinkNodeWithState (S1:331-335), toNormalSinkNodeEx (S1:339-345);
    // `isRelevantSink(node.asNodeOrImplicitRead())` of Stage1::sinkNode (S1:714-722).
    SourceNode(g,nx,s) :- CfSource(g,n,s), NxNode(nx,n), !FullBarrier(g,nx), !StateBarrier(g,nx,s);
    SinkWithState(g,nx,s) :- CfSink2(g,n,s), NxNodeOrIR(nx,n), !FullBarrier(g,nx), !StateBarrier(g,nx,s);
    RelevantSink(g,nx) :- CfSink1(g,n), NxNodeOrIR(nx,n);
    ToNormalSink(g,nx,r) :- CfSink1(g,n), NxNodeOrIR(nx,n), NxNode(r,n);
    ToNormalSink(g,nx,r) :- Sink2Any(g,n), NxNodeOrIR(nx,n), NxNode(r,n);
    // localFlowStepEx (S1:375-378) with stepFilter (S1:349-354). The shared step relation is the
    // first atom: decomposition keeps the written order and launches one block per root tile, so a
    // configuration-first body (11 roots) ran on 11 of the GPU's 142 SMs (BOTTLENECK.md B1).
    LocalStepM(g,a,b,m) :- LfsImpl(a,b,m), Cfg(g), !OutBarrier(g,a), !InBarrier(g,b), !FullBarrier(g,a), !FullBarrier(g,b);
    // additionalLocalFlowStep (S1:383-391), additionalLocalStateStep (S1:393-404) with stateStepFilter (S1:358-364).
    AddLocalM(g,a,b,m) :- CfAddStep(g,n1,n2,m), NodeEncl(n1,c), NodeEncl(n2,c), NxNodeOrIR(a,n1), NxNode(b,n2),
        !OutBarrier(g,a), !InBarrier(g,b), !FullBarrier(g,a), !FullBarrier(g,b);
    AddLocalStateM(g,a,s1,b,s2,m) :- CfAddStepS(g,n1,s1,n2,s2,m), NodeEncl(n1,c), NodeEncl(n2,c), NxNodeOrIR(a,n1), NxNode(b,n2),
        !OutBarrier(g,a), !InBarrier(g,b), !FullBarrier(g,a), !FullBarrier(g,b),
        !OutBarrierS(g,a,s1), !InBarrierS(g,b,s2), !StateBarrier(g,a,s1), !StateBarrier(g,b,s2);
    // jumpStepEx1 (S1:409-417), additionalJumpStep1 (S1:422-431), additionalJumpStateStep (S1:433-445).
    Jump(g,a,b) :- NoEqSS(g,k.t), JumpStep(n1,n2), NxNode(a,n1), NxNode(b,n2),
        !OutBarrier(g,a), !InBarrier(g,b), !FullBarrier(g,a), !FullBarrier(g,b);
    AddJumpM(g,a,b,m) :- CfAddStep(g,n1,n2,m), NoEqSS(g,k.t), NodeEncl(n1,c1), NodeEncl(n2,c2), where c1 != c2,
        NxNodeOrIR(a,n1), NxNode(b,n2), !OutBarrier(g,a), !InBarrier(g,b), !FullBarrier(g,a), !FullBarrier(g,b);
    AddJumpStateM(g,a,s1,b,s2,m) :- CfAddStepS(g,n1,s1,n2,s2,m), NoEqSS(g,k.t), NodeEncl(n1,c1), NodeEncl(n2,c2), where c1 != c2,
        NxNodeOrIR(a,n1), NxNode(b,n2), !OutBarrier(g,a), !InBarrier(g,b), !FullBarrier(g,a), !FullBarrier(g,b),
        !OutBarrierS(g,a,s1), !InBarrierS(g,b,s2), !StateBarrier(g,a,s1), !StateBarrier(g,b,s2);
    // readSetEx (S1:448-461).
    ReadSet(g,a,cs,b) :- ReadEx(a,cs,b), Cfg(g), !OutBarrier(g,a), !InBarrier(g,b), !FullBarrier(g,a), !FullBarrier(g,b);
    ReadSet(g,a,cs,b) :- CfImplicitRead(g,n,cs), NxIR(b,n), NxNode(a,n), !FullBarrier(g,a);
    ReadSet(g,b,cs,b) :- CfImplicitRead(g,n,cs), NxIR(b,n);
    // storeUnrestricted (S1:473-478), hasReadStep (S1:481), store (S1:484-489).
    StoreU(g,a,c,b,t1,t2) :- StoreEx(a,c,b,t1,t2), Cfg(g), !OutBarrier(g,a), !InBarrier(g,b), !FullBarrier(g,a), !FullBarrier(g,b);
    HasReadStep(g,c) :- ReadSet(g,_,cs,_), ReadContent(cs,c);
    Store(g,a,c,b,t1,t2) :- StoreU(g,a,c,b,t1,t2), HasReadStep(g,c);

    // ---- inner Stage1 ----
    // fwdFlow (S1:524-567). RA r1: source, `if hasSourceCallCtx()` folded per configuration.
    F(g,n,k.t) :- SourceNode(g,n,_), HasSrcCtx(g,k.t);
    F(g,n,k.f) :- SourceNode(g,n,_), HasSrcCtx(g,k.f);
    // RA r5/r6/r11: local steps keep cc.
    EdgeL(g,a,b) :- LocalStepM(g,a,b,_);
    EdgeL(g,a,b) :- AddLocalM(g,a,b,_);
    EdgeL(g,a,b) :- AddLocalStateM(g,a,_,b,_,_);
    EdgeJ(g,a,b) :- Jump(g,a,b);
    EdgeJ(g,a,b) :- AddJumpM(g,a,b,_);
    EdgeJ(g,a,b) :- AddJumpStateM(g,a,_,b,_,_);
    F(g,n,cc) :- F(g,m,cc), EdgeL(g,m,n);
    StoreP(g,a,b) :- Store(g,a,_,b,_,_), UseFieldFlow(g,k.t);
    StoreCB(g,a,c) :- Store(g,a,c,b,_,_), UseFieldFlow(g,k.t), !FullBarrier(g,b);
    StoreC(g,a,c,b) :- Store(g,a,c,b,_,_);
    // RA r7/r8/r9: jumps reset cc.
    F(g,n,k.f) :- F(g,m,_), EdgeJ(g,m,n);
    // RA r10: store (fwdFlow delta x useFieldFlow, then project#store).
    F(g,n,cc) :- F(g,m,cc), StoreP(g,m,n);
    // RA r1/r2: read through a consumed content set.
    F(g,n,cc) :- FCCS(g,cs,_), FRS(g,cs,n,cc);
    // RA r3/r4: flow in, call-context-reduced dispatch.
    F(g,p,k.t) :- FIRV(g,call,target,arg,p), VISF(g,call,target);
    // RA r14: flow out of a callable entered without context.
    F(g,out,k.f) :- FRP(g,pos,k.f), Vrpo(call,pos,out), !FullBarrier(g,out);
    // RA r12/r13: flow through.
    F(g,n,cc) :- FOFA(g,call,kd,n), FIE(g,call,dis,cc), where kd != dis;
    // RA r15/r16/r17: flow in (fwdFlowIn S1:571-589, inlined).
    F(g,p,k.t) :- F(g,arg,k.f), Vpa(call,p,arg), !FullBarrier(g,p);
    F(g,p,k.t) :- F(g,arg,k.t), Vpa(call,p,arg), !Reduced(call), !FullBarrier(g,p);

    // fwdFlowIsEntered (S1:608-613) over the three fwdFlowIn branches.
    FIE(g,call,dis,k.f) :- F(g,arg,k.f), Vpa(call,p,arg), !FullBarrier(g,p), Disallowed(p,dis);
    FIE(g,call,dis,k.t) :- F(g,arg,k.t), Vpa(call,p,arg), !Reduced(call), !FullBarrier(g,p), Disallowed(p,dis);
    FIE(g,call,dis,k.t) :- FIRV(g,call,target,arg,p), VISF(g,call,target), Disallowed(p,dis);
    // fwdFlowInReducedViableImplInSomeCallContext (S1:616-624), stored as CodeQL's reorder_0_3_1_2.
    FIRV(g,call,target,arg,p) :- F(g,arg,k.t), Vpa(call,p,arg), Reduced(call), ParamEncl(p,target), !FullBarrier(g,p);
    // viableImplInSomeFwdFlowCallContextExt (S1:632-637).
    VISF(g,call,target) :- FIE(g,ctx,_,_), ViableCtx(call,ctx,target);
    // fwdFlowConsCand (S1:653-660), fwdFlowConsCandSet (S1:667-670).
    FCC(g,c) :- F(g,mid,_), StoreCB(g,mid,c);
    FCCS(g,cs,c) :- FCC(g,c), ReadContent(cs,c);
    // fwdFlowReadSet (S1:642-647), fwdFlowReturnPosition (S1:673-678).
    FRS(g,cs,n,cc) :- F(g,mid,cc), ReadSet(g,mid,cs,n);
    FRP(g,pos,cc) :- F(g,ret,cc), RetPos(ret,pos);
    // fwdFlowOutFromArg (S1:692-694) = fwdFlowOut(.., true) with kind.asSome().
    FOFA(g,call,o,out) :- FRP(g,pos,k.t), Vrpo(call,pos,out), !FullBarrier(g,out), PosKindSome(pos,o);

    // fwdFlow/1, flow states and sinks (S1:639, 696-722).
    Fp(g,n) :- F(g,n,_);
    SSF(g,s1,s2) :- AddLocalStateM(g,n1,s1,_,s2,_), Fp(g,n1);
    SSF(g,s1,s2) :- AddJumpStateM(g,n1,s1,_,s2,_), Fp(g,n1);
    FS(g,s) :- SourceNode(g,_,s);
    FS(g,s) :- FS(g,s0), SSF(g,s0,s);
    Sink(g,n,s) :- Fp(g,n), RelevantSink(g,n), FS(g,s);
    Sink(g,n,s) :- Fp(g,n), FS(g,s), SinkWithState(g,n,s);
    // viableReturnPosOutNodeCandFwd1 (S1:818-821), viableParamArgNodeCandFwd1 (S1:832-834).
    VRPOF1(g,call,pos,out) :- FRP(g,pos,_), Vrpo(call,pos,out);
    VPAF1(g,call,p,arg) :- F(g,arg,k.f), Vpa(call,p,arg), !FullBarrier(g,p);
    VPAF1(g,call,p,arg) :- F(g,arg,k.t), Vpa(call,p,arg), !Reduced(call), !FullBarrier(g,p);
    VPAF1(g,call,p,arg) :- FIRV(g,call,target,arg,p), VISF(g,call,target);

    // revFlow (S1:731-734) = revFlow0 (S1:737-783) restricted to fwdFlow. revFlow0's arms read only
    // revFlow and the other SCC members, so the recursion runs on revFlow directly (each arm
    // filtered by fwdFlow/1) and revFlow0 is evaluated once over the final relations below.
    R(g,n,k.t) :- Sink(g,n,_), HasSinkCtx(g,k.t), Fp(g,n);
    R(g,n,k.f) :- Sink(g,n,_), HasSinkCtx(g,k.f), Fp(g,n);
    R(g,n,b) :- R(g,m,b), EdgeL(g,n,m), Fp(g,n);
    R(g,n,k.f) :- R(g,m,_), EdgeJ(g,n,m), Fp(g,n);
    R(g,n,b) :- RS(g,c,n,b), RCC(g,c), Fp(g,n);
    R(g,n,b) :- R(g,m,b), ReadSet(g,n,cs,m), FCCS(g,cs,_), Fp(g,n);
    R(g,arg,k.f) :- R(g,p,k.f), VPAF1(g,_,p,arg), Fp(g,arg);
    R(g,ret,k.t) :- RO(g,pos), RetPos(ret,pos), Fp(g,ret);
    R(g,n,b) :- RIR(g,call,kd,b), RITR(g,call,dis,n), where kd != dis, Fp(g,n);
    // revFlowConsCand (S1:789-796), revFlowStore (S1:799-805).
    RCC(g,c) :- R(g,mid,_), ReadSet(g,node,cs,mid), Fp(g,node), FCCS(g,cs,c);
    RS(g,c,n,b) :- R(g,mid,b), StoreC(g,n,c,mid), FCC(g,c);
    // revFlowOut (S1:824-829), revFlowInToReturn (S1:844-851), revFlowIsReturned (S1:859-864).
    RO(g,pos) :- R(g,out,_), VRPOF1(g,_,pos,out);
    RITR(g,call,dis,arg) :- R(g,p,k.t), VPAF1(g,call,p,arg), Disallowed(p,dis);
    RIR(g,call,kd,b) :- R(g,out,b), FOFA(g,call,kd,out);
    // revFlow0 over the final revFlow.
    R0(g,n,k.t) :- Sink(g,n,_), HasSinkCtx(g,k.t);
    R0(g,n,k.f) :- Sink(g,n,_), HasSinkCtx(g,k.f);
    R0(g,n,b) :- R(g,m,b), EdgeL(g,n,m);
    R0(g,n,k.f) :- R(g,m,_), EdgeJ(g,n,m);
    R0(g,n,b) :- RS(g,c,n,b), RCC(g,c);
    R0(g,n,b) :- R(g,m,b), ReadSet(g,n,cs,m), FCCS(g,cs,_);
    R0(g,arg,k.f) :- R(g,p,k.f), VPAF1(g,_,p,arg);
    R0(g,ret,k.t) :- RO(g,pos), RetPos(ret,pos);
    R0(g,n,b) :- RIR(g,call,kd,b), RITR(g,call,dis,n), where kd != dis;

    // After the reverse fixpoint (S1:866-960).
    Rp(g,n) :- R(g,n,_);
    SSR(g,s1,s2) :- AddLocalStateM(g,n1,s1,n2,s2,_), Rp(g,n1), Rp(g,n2), FS(g,s1), FS(g,s2);
    SSR(g,s1,s2) :- AddJumpStateM(g,n1,s1,n2,s2,_), Rp(g,n1), Rp(g,n2), FS(g,s1), FS(g,s2);
    RFS(g,s) :- Sink(g,n,s), Rp(g,n), FS(g,s);
    RFS(g,s) :- RFS(g,s0), SSR(g,s,s0);
    RIRS(g,c) :- RCC(g,c), RS(g,c,_,_);
    StoreStepCand(g,a,c,b,t1,t2) :- RIRS(g,c), Store(g,a,c,b,t1,t2), Rp(g,b);
    ReadStepCand(g,a,c,b) :- RIRS(g,c), ReadContent(cs,c), ReadSet(g,a,cs,b), Rp(g,b);
    TFNC(g,n) :- R(g,n,k.t), F(g,n,k.t), !InBarrier(g,n), !OutBarrier(g,n);
    RFCNC(g,c,kd) :- TFNC(g,r), RetEncl(r,c), RetKind(r,kd);
    PMFT(g,p,k.t) :- TFNC(g,p), ParamEncl(p,c), RFCNC(g,c,kd), Pfta(p,kd);
    PMFT(g,p,k.f) :- TFNC(g,p), ParamEncl(p,c), RFCNC(g,c,kd), Pfta(p,kd);
    RMFT(g,r,kd) :- TFNC(g,r), RetKind(r,kd);
    CMFTR(g,call) :- RIR(g,call,kd,b), RITR(g,call,dis,arg), R(g,arg,b), where kd != dis;

    // ---- ImplStage1 after the fixpoint ----
    // localStepNodeCand1 (S1:1242-1259), localStateStepNodeCand1 (S1:1262-1273).
    LSNC1(g,a,b,k.t,t,lcc,m) :- LocalStepM(g,a,b,m), Rp(g,a), Rp(g,b), NxType(a,t), NxEncl(a,c), LccRel(lcc,c),
        !LccUnreach(lcc,a), !LccUnreach(lcc,b);
    LSNC1(g,a,b,k.f,t,lcc,m) :- AddLocalM(g,a,b,m), Rp(g,a), Rp(g,b), NxType(b,t), NxEncl(a,c), LccRel(lcc,c),
        !LccUnreach(lcc,a), !LccUnreach(lcc,b);
    LSSNC1(g,a,s1,b,s2,t,lcc,m) :- AddLocalStateM(g,a,s1,b,s2,m), Rp(g,a), Rp(g,b), NxType(b,t), NxEncl(a,c),
        LccRel(lcc,c), !LccUnreach(lcc,a), !LccUnreach(lcc,b);
    // viableReturnPosOutNodeCand1 (S1:1276-1279), flowOutOfCallNodeCand1/4 (S1:1287-1298).
    VRPONC1(g,call,pos,out) :- VRPOF1(g,call,pos,out), Rp(g,out);
    FOOC(g,call,ret,kd,out) :- VRPONC1(g,call,pos,out), RetPos(ret,pos), PosKind(pos,kd), Rp(g,ret),
        !OutBarrier(g,ret), !InBarrier(g,out);
    // viableParamArgNodeCand1 (S1:1301-1304), flowIntoCallNodeCand1/3 (S1:1311-1316).
    VPANC1(g,call,p,arg) :- VPAF1(g,call,p,arg), Rp(g,arg);
    FICNC(g,call,arg,p) :- VPANC1(g,call,p,arg), Rp(g,p), !OutBarrier(g,arg), !InBarrier(g,p);
    // returnCallEdge1 (S1:1330-1339), returnCallEdgeInCtx1 (S1:1347-1352).
    RCE1(g,c,q,call,out) :- FOOC(g,call,ret,_,out), RetEncl(ret,c), SndScope(ret,q);
    RCE1(g,c,q,call,out) :- FOOC(g,call,ret,_,out), RetEncl(ret,c), ParamRetScope(ret,q);
    RCEC1(g,c,q,call,out,ctx) :- RCE1(g,c,q,call,out), ViableCtx(call,ctx,c);
    // branch (S1:1385-1393), join (S1:1401-1409): strictcount of distinct callables (+ 0: no
    // getAdditionalFlowIntoCallNodeTerm, chk_additionalTerm empty).
    BrC(g,arg,c) :- FICNC(g,_,arg,p), NxEncl(p,c);
    BrGe2(g,arg,c) :- BrC(g,arg,c), BrC(g,arg,c0), where c0 < c;
    BrGe3(g,arg) :- BrGe2(g,arg,c), BrGe2(g,arg,c0), where c0 < c;
    BrBig(g,arg) :- Limit1(g,k.t), BrGe2(g,arg,_);
    BrBig(g,arg) :- Limit1(g,k.f), BrGe3(g,arg);
    JnC(g,p,c) :- FICNC(g,_,n,p), NxEncl(n,c);
    JnGe2(g,p,c) :- JnC(g,p,c), JnC(g,p,c0), where c0 < c;
    JnGe3(g,p) :- JnGe2(g,p,c), JnGe2(g,p,c0), where c0 < c;
    JnBig(g,p) :- Limit1(g,k.t), JnGe2(g,p,_);
    JnBig(g,p) :- Limit1(g,k.f), JnGe3(g,p);
    // flowIntoCallNodeCand1/4 (S1:1440-1453): allowsFieldFlow iff min(branch, join) <= limit or
    // ignoreFieldFlowBranchLimit(p's callable).
    FICNCA(g,call,arg,p,k.t) :- FICNC(g,call,arg,p), !BrBig(g,arg);
    FICNCA(g,call,arg,p,k.t) :- FICNC(g,call,arg,p), !JnBig(g,p);
    FICNCA(g,call,arg,p,k.t) :- FICNC(g,call,arg,p), NxEncl(p,c), IgnoreBL(c);
    FICNCA(g,call,arg,p,k.f) :- FICNC(g,call,arg,p), BrBig(g,arg), JnBig(g,p), NxEncl(p,c), !IgnoreBL(c);
    // simpleDispatchFanoutOnReturn (S1:1341-1344): strictcount of distinct (callable, scope).
    SdNotMin(g,call,out,c,q) :- RCE1(g,c,q,call,out), RCE1(g,c0,_,call,out), where c0 < c;
    SdNotMin(g,call,out,c,q) :- RCE1(g,c,q,call,out), RCE1(g,c,q0,call,out), where q0 < q;
    SdGe2(g,call,out) :- SdNotMin(g,call,out,_,_);
    SdGe3(g,call,out) :- SdNotMin(g,call,out,c,_), SdNotMin(g,call,out,c0,_), where c0 < c;
    SdGe3(g,call,out) :- SdNotMin(g,call,out,c,q), SdNotMin(g,call,out,c,q0), where q0 < q;
    SdBig(g,call,out) :- Limit1(g,k.t), SdGe2(g,call,out);
    SdBig(g,call,out) :- Limit1(g,k.f), SdGe3(g,call,out);
    // ctxDispatchFanoutOnReturn/2 (S1:1354-1366): one count per (call, ctx) satisfying the body;
    // ctxDispatchFanoutOnReturn/1 (S1:1368-1370) is their max M, compared with 0 and the limit.
    CtxBody(g,out,ctx,call) :- SdGe2(g,call,out), !R(g,out,k.f), CallEncl(call,c), RCE1(g,c,_,ctx,_), MayBenefit(call);
    CtxExists(g,out) :- CtxBody(g,out,_,_);
    CtxNotMin(g,out,ctx,call,c,q) :- RCEC1(g,c,q,call,out,ctx), RCEC1(g,c0,_,call,out,ctx), where c0 < c;
    CtxNotMin(g,out,ctx,call,c,q) :- RCEC1(g,c,q,call,out,ctx), RCEC1(g,c,q0,call,out,ctx), where q0 < q;
    MGe1(g,out) :- CtxBody(g,out,ctx,call), RCEC1(g,_,_,call,out,ctx);
    MGe2(g,out) :- CtxBody(g,out,ctx,call), CtxNotMin(g,out,ctx,call,_,_);
    MGe3(g,out) :- CtxBody(g,out,ctx,call), CtxNotMin(g,out,ctx,call,c,_), CtxNotMin(g,out,ctx,call,c0,_), where c0 < c;
    MGe3(g,out) :- CtxBody(g,out,ctx,call), CtxNotMin(g,out,ctx,call,c,q), CtxNotMin(g,out,ctx,call,c,q0), where q0 < q;
    MBig(g,out) :- Limit1(g,k.t), MGe2(g,out);
    MBig(g,out) :- Limit1(g,k.f), MGe3(g,out);
    // dispatchFanoutOnReturn (S1:1372-1377): some value j in (0, limit] (DT) / above the limit (DF).
    DT(g,out) :- CtxExists(g,out), MGe1(g,out), !MBig(g,out);
    DT(g,out) :- RCE1(g,_,_,call,out), !CtxExists(g,out), !SdBig(g,call,out);
    DF(g,out) :- MBig(g,out);
    DF(g,out) :- RCE1(g,_,_,call,out), !CtxExists(g,out), SdBig(g,call,out);
    // flowOutOfCallNodeCand1/5 (S1:1419-1432).
    FOOCA(g,call,ret,kd,out,k.t) :- FOOC(g,call,ret,kd,out), DT(g,out);
    FOOCA(g,call,ret,kd,out,k.t) :- FOOC(g,call,ret,kd,out), DF(g,out), RetEncl(ret,c), IgnoreBL(c);
    FOOCA(g,call,ret,kd,out,k.f) :- FOOC(g,call,ret,kd,out), DF(g,out), RetEncl(ret,c), !IgnoreBL(c);
    // Stage1::callEdgeArgParam (S1:962-974), Stage1::callEdgeReturn (S1:976-982).
    CEAP(g,call,c,arg,p,k.t) :- FICNCA(g,call,arg,p,_), ParamEncl(p,c);
    CEAP(g,call,c,arg,p,k.f) :- FICNCA(g,call,arg,p,k.t), ParamEncl(p,c);
    CER(g,call,c,ret,kd,out,aff) :- FOOCA(g,call,ret,kd,out,aff), RetEncl(ret,c);

    // Stage1NoState::notExpectsContent (S1:1477-1478).
    ExpectsAny(nx) :- ExpectsCs(nx,_);
    NotExp(nx) :- Nx(nx), !ExpectsAny(nx);

    // Stage1WithState::flowState (S1:1505-1528); its same-state steps as one union.
    EdgeWs(g,a,b) :- Ws(g), LocalStepM(g,a,b,_);
    EdgeWs(g,a,b) :- Ws(g), AddLocalM(g,a,b,_);
    EdgeWs(g,a,b) :- Ws(g), Jump(g,a,b);
    EdgeWs(g,a,b) :- Ws(g), AddJumpM(g,a,b,_);
    EdgeWs(g,a,b) :- Ws(g), Store(g,a,_,b,_,_);
    EdgeWs(g,a,b) :- Ws(g), ReadSet(g,a,_,b);
    EdgeWs(g,a,b) :- Ws(g), FICNC(g,_,a,b);
    EdgeWs(g,a,b) :- Ws(g), FOOC(g,_,a,_,b);
    FS2(g,n,s) :- Ws(g), SourceNode(g,n,s), Rp(g,n), RFS(g,s), !StateBarrier(g,n,s);
    FS2(g,n,s) :- FS2(g,m,s0), AddLocalStateM(g,m,s0,n,s,_), Rp(g,n), RFS(g,s), !StateBarrier(g,n,s);
    FS2(g,n,s) :- FS2(g,m,s0), AddJumpStateM(g,m,s0,n,s,_), Rp(g,n), RFS(g,s), !StateBarrier(g,n,s);
    FS2(g,n,s) :- FS2(g,m,s), EdgeWs(g,m,n), Rp(g,n), RFS(g,s), !StateBarrier(g,n,s);
    // Nd members and subclasses (S1:1532-1572).
    WsNdType(g,n,s,t) :- FS2(g,n,s), NxType(n,t);
    WsNdEncl(g,n,s,c) :- FS2(g,n,s), NxEncl(n,c);
    WsArg(g,n,s) :- FS2(g,n,s), IsArg(n);
    WsParam(g,n,s) :- FS2(g,n,s), IsParam(n);
    WsRet(g,n,s) :- FS2(g,n,s), IsRet(n);
    WsOut(g,n,s) :- FS2(g,n,s), IsOut(n);
    WsCasting(g,n,s) :- FS2(g,n,s), IsCasting(n);
    WsRetKind(g,n,s,kd) :- FS2(g,n,s), RetKind(n,kd);
    WsRetPos(g,n,s,pos) :- FS2(g,n,s), RetPos(n,pos);
    // sourceNode, sinkNode, notExpectsContent, parameter/returnMayFlowThrough (S1:1581-1674);
    // Stage1WithState::revFlow/1 (S1:1593) equals flowState, which implies Stage1::revFlow.
    WsSource(g,n,s) :- SourceNode(g,n,s), FS2(g,n,s);
    WsSink(g,n,s) :- Sink(g,n,s), FS2(g,n,s);
    WsNotExp(g,n,s) :- FS2(g,n,s), NotExp(n);
    WsPMFT(g,n,s,e) :- PMFT(g,n,e), FS2(g,n,s), IsParam(n);
    WsRMFT(g,n,s,kd) :- RMFT(g,n,kd), FS2(g,n,s), IsRet(n);
    // storeStepCand, readStepCand, callEdgeArgParam, callEdgeReturn, jumpStepEx (S1:1609-1684):
    // both ends in the same state, with the state's in/out barriers.
    WsStoreStepCand(g,a,s,c,b,t1,t2) :- StoreStepCand(g,a,c,b,t1,t2), FS2(g,a,s), FS2(g,b,s), !OutBarrierS(g,a,s), !InBarrierS(g,b,s);
    WsReadStepCand(g,a,s,c,b) :- ReadStepCand(g,a,c,b), FS2(g,a,s), FS2(g,b,s), !OutBarrierS(g,a,s), !InBarrierS(g,b,s);
    WsCEAP(g,call,c,a,s,p,e) :- CEAP(g,call,c,a,p,e), FS2(g,a,s), FS2(g,p,s), !OutBarrierS(g,a,s), !InBarrierS(g,p,s);
    WsCER(g,call,c,r,s,kd,o,aff) :- CER(g,call,c,r,kd,o,aff), FS2(g,r,s), FS2(g,o,s), !OutBarrierS(g,r,s), !InBarrierS(g,o,s);
    WsJump(g,a,s,b) :- Jump(g,a,b), FS2(g,a,s), FS2(g,b,s), !OutBarrierS(g,a,s), !InBarrierS(g,b,s);
    // additionalJumpStep (S1:1686-1700).
    WsAddJump(g,a,s,b,s,m) :- AddJumpM(g,a,b,m), FS2(g,a,s), FS2(g,b,s), !OutBarrierS(g,a,s), !InBarrierS(g,b,s);
    WsAddJump(g,a,s1,b,s2,m) :- AddJumpStateM(g,a,s1,b,s2,m), FS2(g,a,s1), FS2(g,b,s2);
    // localStep1 (S1:1703-1720) as its two arms, isStateStep (S1:1722-1729).
    WsLS1a(g,a,s,b,pv,t,lcc,m) :- LSNC1(g,a,b,pv,t,lcc,m), FS2(g,a,s), FS2(g,b,s), !OutBarrierS(g,a,s), !InBarrierS(g,b,s);
    WsLS1b(g,a,s1,b,s2,t,lcc,m) :- LSSNC1(g,a,s1,b,s2,t,lcc,m), FS2(g,a,s1), FS2(g,b,s2);
    WsIsStateStep(g,a,s1,b,s2) :- LSSNC1(g,a,s1,b,s2,_,_,_), where s1 != s2, FS2(g,a,s1), FS2(g,b,s2);
    };
    let ls1: Vec<u32> = WsLS1a.flat_map(|r| [r.0, r.1, r.2, r.3, r.2, r.4, r.5, r.6, r.7])
        .chain(WsLS1b.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, k.f, r.5, r.6, r.7])).collect();
    $crate::Results { relations: vec![
        ("out_fwdFlow", 3, F.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_fwdFlowConsCand", 2, FCC.flat_map(|r| [r.0, r.1]).collect()),
        ("out_fwdFlowConsCandSet", 3, FCCS.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_fwdFlowReadSet", 4, FRS.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_fwdFlowReturnPosition", 3, FRP.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_fwdFlowOutFromArg", 4, FOFA.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_fwdFlowIsEntered", 4, FIE.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        // export order (call, arg, p, target)
        ("out_fwdFlowInReduced", 5, FIRV.flat_map(|r| [r.0, r.1, r.3, r.4, r.2]).collect()),
        ("out_viableImplInSomeFwdFlowCallContextExt", 3, VISF.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_fwdFlowState", 2, FS.flat_map(|r| [r.0, r.1]).collect()),
        ("out_stateStepFwd", 3, SSF.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_sinkNode", 3, Sink.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_viableReturnPosOutNodeCandFwd1", 4, VRPOF1.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_viableParamArgNodeCandFwd1", 4, VPAF1.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_revFlow", 3, R.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_revFlow0", 3, R0.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_revFlowConsCand", 2, RCC.flat_map(|r| [r.0, r.1]).collect()),
        ("out_revFlowStore", 4, RS.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_revFlowOut", 2, RO.flat_map(|r| [r.0, r.1]).collect()),
        ("out_revFlowInToReturn", 4, RITR.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_revFlowIsReturned", 4, RIR.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_stateStepRev", 3, SSR.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_revFlowState", 2, RFS.flat_map(|r| [r.0, r.1]).collect()),
        ("out_revFlowIsReadAndStored", 2, RIRS.flat_map(|r| [r.0, r.1]).collect()),
        ("out_storeStepCand", 6, StoreStepCand.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_readStepCand", 4, ReadStepCand.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_throughFlowNodeCand", 2, TFNC.flat_map(|r| [r.0, r.1]).collect()),
        ("out_returnFlowCallableNodeCand", 3, RFCNC.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_parameterMayFlowThrough", 3, PMFT.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_returnMayFlowThrough", 3, RMFT.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_callMayFlowThroughRev", 2, CMFTR.flat_map(|r| [r.0, r.1]).collect()),
        ("out_fullBarrier", 2, FullBarrier.flat_map(|r| [r.0, r.1]).collect()),
        ("out_stateBarrier", 3, StateBarrier.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_inBarrier", 2, InBarrier.flat_map(|r| [r.0, r.1]).collect()),
        ("out_inBarrierS", 3, InBarrierS.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_outBarrier", 2, OutBarrier.flat_map(|r| [r.0, r.1]).collect()),
        ("out_outBarrierS", 3, OutBarrierS.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_sourceNode", 3, SourceNode.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_sinkNodeWithState", 3, SinkWithState.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_toNormalSinkNodeEx", 3, ToNormalSink.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_localFlowStepEx", 4, LocalStepM.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_additionalLocalFlowStep", 4, AddLocalM.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_additionalLocalStateStep", 6, AddLocalStateM.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_jumpStepEx1", 3, Jump.flat_map(|r| [r.0, r.1, r.2]).collect()),
        ("out_additionalJumpStep1", 4, AddJumpM.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_additionalJumpStateStep", 6, AddJumpStateM.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_readSetEx", 4, ReadSet.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_storeUnrestricted", 6, StoreU.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_hasReadStep", 2, HasReadStep.flat_map(|r| [r.0, r.1]).collect()),
        ("out_store", 6, Store.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_localStepNodeCand1", 7, LSNC1.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5, r.6]).collect()),
        ("out_localStateStepNodeCand1", 8, LSSNC1.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7]).collect()),
        ("out_viableReturnPosOutNodeCand1", 4, VRPONC1.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_flowOutOfCallNodeCand1", 5, FOOC.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
        ("out_flowOutOfCallNodeCand1Aff", 6, FOOCA.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_viableParamArgNodeCand1", 4, VPANC1.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_flowIntoCallNodeCand1", 4, FICNC.flat_map(|r| [r.0, r.1, r.2, r.3]).collect()),
        ("out_flowIntoCallNodeCand1Aff", 5, FICNCA.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
        ("out_returnCallEdge1", 5, RCE1.flat_map(|r| [r.0, r.1, r.2, r.3, r.4]).collect()),
        ("out_returnCallEdgeInCtx1", 6, RCEC1.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_callEdgeArgParam", 6, CEAP.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5]).collect()),
        ("out_callEdgeReturn", 7, CER.flat_map(|r| [r.0, r.1, r.2, r.3, r.4, r.5, r.6]).collect()),
        ("out_notExpectsContent", 1, NotExp.map(|r| r.0).collect()),
        ("out_wsFlowState", 3, FS2.clone().flat_map(|r| [r.0, r.1, r.2]).collect()),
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
        ("out_wsRevFlow", 3, FS2.flat_map(|r| [r.0, r.1, r.2]).collect()),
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
