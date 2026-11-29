//! CodeQL data-flow Stage 1 (`DataFlowImplStage1.qll`, inner `Stage1` module, CLI 2.25.5 /
//! `codeql-cli/v2.25.5`) for every configuration at once: column 0 of every per-configuration
//! relation is the configuration. Rule comments cite the QL source lines (`S1:<line>`) and the
//! executed RA union arm (`RA rN`, `ExceptionXssFlow::Stage1::Stage1::fwdFlow/2` in the vue-core
//! evaluator log) where CodeQL's join order is followed. Booleans are the codes `k.t` / `k.f`.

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
    ) = cq_datalog::datalog! {
     pipeline { $($pipeline)* }
     struct CodeqlStage1;
     // ---- per-configuration inputs (g = configuration) ----
     relation SourceNode(g:u32,n:u32,s:u32) = (facts.in_sourceNode);
     relation HasSrcCtx(g:u32,b:u32) = (facts.in_hasSourceCallCtx);
     relation HasSinkCtx(g:u32,b:u32) = (facts.in_hasSinkCallCtx);
     relation UseFieldFlow(g:u32,b:u32) = (facts.in_useFieldFlow);
     relation LocalStep(g:u32,a:u32,b:u32) = (facts.in_localFlowStepEx);
     relation AddLocal(g:u32,a:u32,b:u32) = (facts.in_additionalLocalFlowStep);
     relation AddLocalState(g:u32,a:u32,s1:u32,b:u32,s2:u32) = (facts.in_additionalLocalStateStep);
     relation Jump(g:u32,a:u32,b:u32) = (facts.in_jumpStepEx1);
     relation AddJump(g:u32,a:u32,b:u32) = (facts.in_additionalJumpStep1);
     relation AddJumpState(g:u32,a:u32,s1:u32,b:u32,s2:u32) = (facts.in_additionalJumpStateStep);
     relation Store(g:u32,a:u32,c:u32,b:u32,t1:u32,t2:u32) = (facts.in_store);
     relation ReadSet(g:u32,a:u32,cs:u32,b:u32) = (facts.in_readSetEx);
     relation FullBarrier(g:u32,n:u32) = (facts.in_fullBarrier);
     relation InBarrier(g:u32,n:u32) = (facts.in_inBarrier);
     relation OutBarrier(g:u32,n:u32) = (facts.in_outBarrier);
     relation RelevantSink(g:u32,n:u32) = (facts.in_relevantSinkEx);
     relation SinkWithState(g:u32,n:u32,s:u32) = (facts.in_sinkNodeWithState);
     // ---- configuration-independent inputs ----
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
     output F,FCC,FCCS,FRS,FRP,FOFA,FIE,FIRV,VISF,FS,SSF,Sink,VRPOF1,VPAF1,R,R0,RCC,RS,RO,RITR,RIR,SSR,RFS,RIRS,StoreStepCand,ReadStepCand,TFNC,RFCNC,PMFT,RMFT,CMFTR;

    // fwdFlow (S1:524-567). RA r1: source, `if hasSourceCallCtx()` folded per configuration.
    F(g,n,k.t) :- SourceNode(g,n,_), HasSrcCtx(g,k.t);
    F(g,n,k.f) :- SourceNode(g,n,_), HasSrcCtx(g,k.f);
    // RA r5/r6/r11: local steps keep cc.
    EdgeL(g,a,b) :- LocalStep(g,a,b);
    EdgeL(g,a,b) :- AddLocal(g,a,b);
    EdgeL(g,a,b) :- AddLocalState(g,a,_,b,_);
    EdgeJ(g,a,b) :- Jump(g,a,b);
    EdgeJ(g,a,b) :- AddJump(g,a,b);
    EdgeJ(g,a,b) :- AddJumpState(g,a,_,b,_);
    F(g,n,cc) :- F(g,m,cc), EdgeL(g,m,n);
    StoreP(g,a,b) :- UseFieldFlow(g,k.t), Store(g,a,_,b,_,_);
    StoreCB(g,a,c) :- UseFieldFlow(g,k.t), Store(g,a,c,b,_,_), !FullBarrier(g,b);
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
    SSF(g,s1,s2) :- AddLocalState(g,n1,s1,_,s2), Fp(g,n1);
    SSF(g,s1,s2) :- AddJumpState(g,n1,s1,_,s2), Fp(g,n1);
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
    RS(g,c,n,b) :- R(g,mid,b), FCC(g,c), StoreC(g,n,c,mid);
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
    SSR(g,s1,s2) :- AddLocalState(g,n1,s1,n2,s2), Rp(g,n1), Rp(g,n2), FS(g,s1), FS(g,s2);
    SSR(g,s1,s2) :- AddJumpState(g,n1,s1,n2,s2), Rp(g,n1), Rp(g,n2), FS(g,s1), FS(g,s2);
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
    };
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
    ] }
}
    };
}
