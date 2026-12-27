//! Script injected into account windows (design §7.3, hardened v0.12).
//!
//! It does only these things:
//! 1. forwards the configured switch shortcuts to the host app;
//! 2. when quota auto-read is on, scans the *visible page text* for
//!    quota lines (percent / reset / extra usage) and reports them —
//!    DOM only. v0.12 removed the guessed-endpoint API probe: the
//!    script makes no network requests of its own at all;
//! 3. watches for unread markers — page-title count/bullet and badge
//!    elements' aria-labels — never chat content;
//! 4. v0.12.3: conservatively detects muse.ai's own error page
//!    (「出错了」 with no chat UI) and reports MMERROR so the host
//!    can auto-retry with backoff; reports MMPAGEOK once a normal
//!    page renders. Ctrl+R / F5 in the account page asks the host
//!    to reload that account (MMKEY:reload);
//! 5. v0.12.2: intercepts chat-attachment downloads that never raise
//!    a native download event (blob:/data: `a[download]` clicks and
//!    showSaveFilePicker) and hands the bytes to the host in base64
//!    chunks for saving into the download directory. Only files the
//!    user explicitly clicked to download are read, capped at
//!    64 MiB; ordinary navigation and previews are untouched.
//! (v0.12.1: the in-page toolbar was removed at the user's request;
//! the account page keeps muse.ai's native full-height layout,
//! with no injected DOM and no top padding.)
//!
//! Signals go into a sequence-numbered queue (`window.__mmSignals`)
//! that the host polls and drains by sequence number. v0.12 dropped
//! the old `document.title` mirror entirely: quota text in the title
//! was visible, clobbered the page title, and a single-slot variable
//! lost signals that arrived between polls. `quotaDone` is only set
//! when the host acks a successful parse (`__mmQuotaAck`), so a
//! failed parse can be retried on focus/visibility.

use crate::store::Shortcuts;

/// Single source for the injected-script version marker. The host
/// probe (`probe_expr`) and the script's own guard both use this
/// constant, so detection can never drift from definition.
pub const INJECT_VERSION: &str = "0.12.3";

/// Host probe: returns the installed script version or 'missing'.
pub fn probe_expr() -> String {
    format!(
        "(function(){{return (window.__mmScanQuota&&window.__mmVersion=== '{}')?window.__mmVersion:'missing';}})()",
        INJECT_VERSION
    )
}

/// Host forced-scan expression (manual refresh).
pub fn scan_expr() -> &'static str {
    "(function(){if(!window.__mmScanQuota)return 'missing';return window.__mmScanQuota(true,true);})()"
}

pub struct InjectConfig<'a> {
    /// Owning account id, stamped into every signal so the host can
    /// verify a signal really came from this account's surface.
    pub account_id: &'a str,
    pub quota_auto_read: bool,
    pub shortcuts: &'a Shortcuts,
    /// Resolved app theme at creation time (first-open background +
    /// color-scheme, so no white flash in dark mode).
    pub dark: bool,
}

fn js_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

pub fn account_window_script(cfg: &InjectConfig) -> String {
    format!(
        r##"(function(){{if(window.__mmInstalled==={ver})return;
if(window.__mmCleanup){{try{{window.__mmCleanup();}}catch(e){{}}}}
window.__mmInstalled={ver};window.__mmVersion={ver};var MM_ACCT={acct};
var mmTimers=[],mmMo=null,mmKeyH=null,mmVisH=null,mmFocusH=null;
window.__mmCleanup=function(){{try{{stopAuto();}}catch(e){{}}mmTimers.forEach(function(t){{clearInterval(t);clearTimeout(t);}});mmTimers=[];
if(mmMo){{try{{mmMo.disconnect();}}catch(e){{}}mmMo=null;}}
if(mmKeyH)document.removeEventListener('keydown',mmKeyH,true);
if(mmVisH)document.removeEventListener('visibilitychange',mmVisH);
if(mmFocusH)window.removeEventListener('focus',mmFocusH);}};
var A={auto};
var SW={sw},PREV={prev},PAL={pal},BG={bg};
// Paint the document background in the app theme colour at
// document-start, before the page's own CSS arrives.
try{{document.documentElement.style.background=BG;
document.documentElement.style.colorScheme={scheme};}}catch(e){{}}
window.__mmSetBg=function(c){{BG=c;try{{document.documentElement.style.background=c;}}catch(e){{}}}};
try{{var l=document.createElement('link');l.rel='preconnect';l.href='https://auth.muse.ai';document.head&&document.head.appendChild(l);}}catch(e){{}}
// Sequence-numbered signal queue. The host polls the whole queue,
// de-duplicates by seq, then prunes via __mmAckSignals. No title
// mirror: quota text never goes through document.title.
window.__mmSignals=[];var mmSeq=0;
function signal(x){{window.__mmSignals.push({{seq:++mmSeq,msg:x,acct:MM_ACCT}});
if(window.__mmSignals.length>100)window.__mmSignals.splice(0,window.__mmSignals.length-100);}}
window.__mmAckSignals=function(upto){{window.__mmSignals=window.__mmSignals.filter(function(s){{return s.seq>upto;}});}};
// Content-ready signal (v0.12.1): DOMContentLoaded fired while the
// SPA shell was still blank, so revealing then flashed a white
// page. Wait until the document finished loading AND real content
// exists (chat/login input, or substantial visible text), then
// signal after a double rAF (timeout fallback: rAF pauses in a
// hidden/offscreen webview). The page's own background colour
// rides along so the host surface matches the page at reveal.
try{{var mmReadySent=false;
var mmPageBg=function(){{try{{var c=getComputedStyle(document.body||document.documentElement).backgroundColor;
var m=/rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\)/.exec(c||'');
if(m&&(!m[4]||parseFloat(m[4])>0)){{var h=function(n){{return ('0'+parseInt(n,10).toString(16)).slice(-2);}};
return '#'+h(m[1])+h(m[2])+h(m[3]);}}}}catch(e){{}}return '';}};
var mmSendReady=function(){{if(mmReadySent)return;mmReadySent=true;
var bg=mmPageBg();signal(bg?'MMREADY:'+bg:'MMREADY');}};
var mmContentReady=function(){{try{{
if(document.readyState!=='complete')return false;
var b=document.body;if(!b)return false;
if(b.querySelector('textarea,input,select,[contenteditable="true"]'))return true;
return b.childElementCount>=3;}}catch(e){{return false;}}}};
var mmReadyTries=0;
var mmWaitReady=function(){{if(mmReadySent)return;
if(mmContentReady()){{var done=false;
var fire=function(){{if(!done){{done=true;mmSendReady();}}}};
requestAnimationFrame(function(){{requestAnimationFrame(fire);}});
setTimeout(fire,350);return;}}
if(++mmReadyTries>=60){{mmSendReady();return;}}
setTimeout(mmWaitReady,250);}};
if(document.readyState==='loading')document.addEventListener('DOMContentLoaded',mmWaitReady);
else mmWaitReady();}}catch(e){{}}
function mods(e,spec){{var p=spec.split('+');return p.indexOf('ctrl')>=0===!!e.ctrlKey&&p.indexOf('alt')>=0===!!e.altKey&&p.indexOf('shift')>=0===!!e.shiftKey&&p.indexOf('meta')>=0===!!e.metaKey;}}
function keyOf(spec){{var p=spec.split('+');return p[p.length-1];}}
mmKeyH=function(e){{var k=(e.key||'').toLowerCase();
if(k==='f5'||((e.ctrlKey||e.metaKey)&&!e.altKey&&k==='r')){{e.preventDefault();signal('MMKEY:reload');}}
else if(mods(e,SW)&&k>='1'&&k<='9'){{e.preventDefault();signal('MMKEY:'+k);}}
else if(mods(e,PREV)&&k===keyOf(PREV)){{e.preventDefault();signal('MMKEY:prev');}}
else if(mods(e,PAL)&&k===keyOf(PAL)){{e.preventDefault();signal('MMKEY:palette');}}}};document.addEventListener('keydown',mmKeyH,true);
// --- Quota scan (visible DOM only) ---
// scanBusy stays set from report until the host acks the parse
// (or a 15s safety timeout), so a manual refresh during that
// window honestly reports "busy" instead of double-scanning.
// quotaDone is set ONLY by a successful host ack; a failed parse
// or a held suspect acks false and focus/visibility may rescan.
var scanBusy=false,quotaDone=false,awaitingAck=false,lastScanAt=0,lastOkAt=0;
var ackTimer=null,retryTimer=null;
function clearRetry(){{if(retryTimer){{clearTimeout(retryTimer);retryTimer=null;}}}}
function scheduleRetry(delay,force){{if(retryTimer||!A)return;
retryTimer=setTimeout(function(){{retryTimer=null;scan(force,false);}},Math.max(500,delay));}}
// v0.12.2 perf: the old scan read the full body text, which
// forces layout over the whole (possibly huge) chat DOM and
// allocates the full transcript as one string — clicking refresh
// froze long chats. This walk touches text nodes only (no layout,
// no full-text concat), pre-filters by keyword on short nodes,
// caps candidates, and stops at a hard time budget.
function domScan(){{
var out=[],seen={{}};
var push=function(raw){{var line=(raw||'').replace(/\s+/g,' ').trim().slice(0,300);
if(!line||seen[line])return;
var hit=/重置|reset|额外|extra/i.test(line)
||(/%|％/.test(line)&&/额度|quota|limit|usage|remaining|剩余|还剩|剩|weekly|used|已用/i.test(line))
||/^(weekly|extra|usage|额度|周额度)/i.test(line);
if(!hit)return;seen[line]=1;out.push(line);
if(out.length>40)out.shift();}};
try{{
if(!document.body)return '';
var walker=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
var node,visited=0,deadline=Date.now()+120;
while((node=walker.nextNode())){{
if((++visited&2047)===0&&Date.now()>deadline)break;
var tx=node.nodeValue||'';
if(tx.length<2||tx.length>600)continue;
if(!/额度|quota|reset|重置|额外|extra|weekly|usage|remaining|剩余|还剩|已用/i.test(tx)&&!(/%|％/.test(tx)&&/剩|used|limit/i.test(tx)))continue;
var line=tx,parent=node.parentElement;
if(parent){{var pt=parent.textContent||'';
if(pt.length<=600)line=pt;}}
push(line);}}
}}catch(e){{}}
return out.slice(-20).join('\n');}}
// scan(force, manual) -> status string for the host:
// 'reported' | 'busy' | 'throttled' | 'disabled' | 'done-recent' |
// 'hidden' | 'not-logged-in' | 'no-percent-on-page' | 'scan-error'.
// Manual refresh bypasses auto-read-off, quotaDone and the 20s
// minimum interval, but never scanBusy. Non-manual force scans
// (hourly, mutation settle) bypass quotaDone only.
function scan(force,manual){{try{{
if(scanBusy){{if(!manual)scheduleRetry(3000,force);return 'busy';}}
if(!A&&!manual)return 'disabled';
var now=Date.now();
if(!force&&quotaDone&&now-lastOkAt<3600000)return 'done-recent';
if(!manual&&now-lastScanAt<20000){{scheduleRetry(20000-(now-lastScanAt)+100,force);return 'throttled';}}
scanBusy=true;lastScanAt=now;clearRetry();
if(document.hidden&&!manual){{scanBusy=false;
if(!quotaDone)signal('MMQUOTAERR:hidden');return 'hidden';}}
var host=location.hostname||'';
if(host.indexOf('auth.')===0||/\/login|\/signin|\/sign-in/.test(location.pathname)){{
scanBusy=false;signal('MMQUOTAERR:not-logged-in');return 'not-logged-in';}}
var txt=domScan();
if(txt&&/%|％/.test(txt)){{awaitingAck=true;
signal('MMQUOTA:page:'+encodeURIComponent(txt.slice(0,2000)));
if(ackTimer)clearTimeout(ackTimer);
ackTimer=setTimeout(function(){{ackTimer=null;awaitingAck=false;scanBusy=false;}},15000);
return 'reported';}}
scanBusy=false;signal('MMQUOTAERR:no-percent-on-page');return 'no-percent-on-page';
}}catch(e){{scanBusy=false;awaitingAck=false;signal('MMQUOTAERR:scan-error');return 'scan-error';}}}}
window.__mmScanQuota=function(force,manual){{return scan(force===true,manual===true);}};
// Host ack after parsing a reported scan: true = accepted/stored,
// false = parse failed or held for confirmation (rescan allowed).
window.__mmQuotaAck=function(ok){{if(ackTimer){{clearTimeout(ackTimer);ackTimer=null;}}
awaitingAck=false;scanBusy=false;
if(ok){{quotaDone=true;lastOkAt=Date.now();}}else{{quotaDone=false;lastOkAt=0;}}}};
var autoTimer=null,autoTries=0;
function stopAuto(){{if(autoTimer){{clearInterval(autoTimer);autoTimer=null;}}}}
function startAuto(){{if(autoTimer||!A)return;autoTries=0;
autoTimer=setInterval(function(){{autoTries++;
if(quotaDone||autoTries>=8){{stopAuto();return;}}scan(false,false);}},15000);
setTimeout(function(){{scan(false,false);}},4000);}}
if(A)startAuto();
// Mutation watch: sampled (bounded records/nodes/text length),
// trailing debounce so a streaming answer is scanned once it
// settles (8s max wait while streaming).
var MO_PATTERN=/周额度|weekly limit|% used|已用\s*\d|剩余\s*\d|还剩\s*\d|剩\s*\d+\s*%|额外\s*\d/i;
function moHit(muts){{
if(/usage|settings/i.test(location.pathname))return true;
var checked=0;
for(var i=0;i<muts.length&&checked<100;i++){{var m=muts[i];
if(m.type==='characterData'){{checked++;
var data=(m.target&&m.target.data)||'';
if(data.length<=600&&MO_PATTERN.test(data))return true;
continue;}}
var nodes=m.addedNodes||[];
for(var j=0;j<nodes.length&&checked<100;j++){{checked++;var node=nodes[j];
// Never textContent a large subtree (streaming containers):
// only short text nodes / leaf elements are quota-shaped.
if(node.nodeType===3){{var tx=node.data||'';
if(tx.length<=600&&MO_PATTERN.test(tx))return true;}}
else if(node.childElementCount!==undefined&&node.childElementCount<=4){{
var et=node.textContent||'';
if(et.length<=600&&MO_PATTERN.test(et))return true;}}}}}}
return false;}}
try{{var moTimer=null,moFirstAt=0;
mmMo=new MutationObserver(function(muts){{if(!A)return;
if(!moHit(muts))return;
var now=Date.now();if(!moFirstAt)moFirstAt=now;
if(moTimer)clearTimeout(moTimer);
var delay=(now-moFirstAt>8000)?0:1500;
moTimer=setTimeout(function(){{moTimer=null;moFirstAt=0;scan(true,false);}},delay);
}});mmMo.observe(document.documentElement,{{childList:true,subtree:true,characterData:true}});}}catch(e){{}}
try{{mmVisH=function(){{if(!document.hidden)scan(false,false);}};document.addEventListener('visibilitychange',mmVisH);
mmFocusH=function(){{scan(false,false);}};window.addEventListener('focus',mmFocusH);
var lastPath=location.pathname;
mmTimers.push(setInterval(function(){{if(location.pathname!==lastPath){{lastPath=location.pathname;
setTimeout(function(){{scan(false,false);}},1200);}}}},2000));}}catch(e){{}}
{dlscript}

// --- Error-page detection (v0.12.3) ---
// Conservative shape check, mirrored in src/lib/pageError.ts:
// error page = short text (<=200) with an error phrase, tiny DOM
// (<=60 elements), and NO composer/input. A chat merely saying
// the phrase always has a composer + long text, so it can never
// trigger. Only page state is judged; nothing is stored.
var mmErrSent=false,mmOkSent=false;
function mmPageKind(){{try{{
var b=document.body;if(!b)return 'unknown';
if(b.querySelector('textarea,[contenteditable="true"],input'))return 'ok';
var els=b.querySelectorAll('*').length;
var tx=(b.textContent||'').replace(/\s+/g,' ').trim();
if(tx.length>0&&tx.length<=200&&els<=60&&/出错了|something went wrong|an error occurred/i.test(tx))return 'error';
if(els>60||tx.length>200)return 'ok';
return 'unknown';}}catch(e){{return 'unknown';}}}}
function mmErrorCheck(){{var kind=mmPageKind();
if(kind==='error'&&!mmErrSent){{mmErrSent=true;signal('MMERROR');}}
else if(kind==='ok'&&!mmOkSent){{mmOkSent=true;signal('MMPAGEOK');}}}}
mmTimers.push(setInterval(mmErrorCheck,2000));
setTimeout(mmErrorCheck,1500);setTimeout(mmErrorCheck,4000);
var lastUnread=null;
function unreadCheck(){{try{{var title=document.title||'';
var m=/^\((\d+)\)/.exec(title);var count=m?parseInt(m[1],10):0;
if(!count&&(title.indexOf('●')===0||title.indexOf('•')===0))count=1;
if(!count){{var els=document.querySelectorAll('[aria-label*="unread" i],[aria-label*="未读"],[data-unread="true"],[class*="unread-badge" i]');
if(els.length>0)count=1;}}
if(count!==lastUnread){{lastUnread=count;signal('MMUNREAD:'+count);}}}}catch(e){{}}}}
mmTimers.push(setInterval(unreadCheck,5000));setTimeout(unreadCheck,3000);
// Host pushes live settings changes into already-open windows.
window.__mmApplyConfig=function(cfg){{try{{if(!cfg)return;
if(cfg.shortcuts){{if(cfg.shortcuts.switchModifier)SW=cfg.shortcuts.switchModifier;
if(cfg.shortcuts.previous)PREV=cfg.shortcuts.previous;
if(cfg.shortcuts.palette)PAL=cfg.shortcuts.palette;}}
if(typeof cfg.autoRead==='boolean'){{var was=A;A=cfg.autoRead;
if(A&&!was){{quotaDone=false;startAuto();
setTimeout(function(){{scan(false,false);}},500);}}
if(!A){{stopAuto();clearRetry();}}}}
}}catch(e){{}}}};
}})();"##,
        ver = js_string(INJECT_VERSION),
        acct = js_string(cfg.account_id),
        auto = if cfg.quota_auto_read { "true" } else { "false" },
        bg = js_string(if cfg.dark { "#12141c" } else { "#f6f7fb" }),
        scheme = js_string(if cfg.dark { "dark" } else { "light" }),
        sw = js_string(&cfg.shortcuts.switch_modifier),
        prev = js_string(&cfg.shortcuts.previous),
        pal = js_string(&cfg.shortcuts.palette),
        dlscript = DOWNLOAD_INTERCEPT_SCRIPT,
    )
}


/// Chat-attachment download interception (v0.12.2), spliced into the
/// account script so it can use the same signal queue. Plain raw
/// string: no format! brace escaping to get wrong.
const DOWNLOAD_INTERCEPT_SCRIPT: &str = r#"
// --- Attachment downloads (blob:/data:/save-picker) ---
// Native on_download never fires for these in some engines, which
// is why clicking a zip attachment in chat did nothing. Intercept
// only explicit download intent, read the blob the user clicked,
// and hand it to the host in chunks; the host saves it into the
// download directory and records the result. Cap 64 MiB.
try{(function(){
if(window.__mmDlInstalled)return;window.__mmDlInstalled=true;
var MAX=64*1024*1024,CHUNK=192*1024;
window.__mmDlPending={};
function b64(buf){var bytes=new Uint8Array(buf),out='';
for(var i=0;i<bytes.length;i+=32768){
out+=String.fromCharCode.apply(null,bytes.subarray(i,i+32768));}
return btoa(out);}
function handOff(blob,name){
if(blob.size>MAX){
signal('MMDLERR:'+encodeURIComponent('附件超过 64 MB 上限，未保存：'+name));
return Promise.resolve();}
return blob.arrayBuffer().then(function(buf){
var chunks=[];
for(var i=0;i<buf.byteLength;i+=CHUNK)chunks.push(b64(buf.slice(i,i+CHUNK)));
if(chunks.length===0)chunks.push('');
var id='dl'+Date.now()+'-'+Math.random().toString(36).slice(2,10);
window.__mmDlPending[id]={name:name,chunks:chunks};
signal('MMDL:'+encodeURIComponent(JSON.stringify(
{id:id,name:name,size:blob.size,chunks:chunks.length})));
setTimeout(function(){delete window.__mmDlPending[id];},180000);
});}
window.__mmDlChunk=function(id,i){
var p=window.__mmDlPending[id];return p?(p.chunks[i]||''):'';};
window.__mmDlClear=function(id){delete window.__mmDlPending[id];};
document.addEventListener('click',function(e){
if(e.defaultPrevented||e.button!==0)return;
var a=(e.target&&e.target.closest)?e.target.closest('a[href]'):null;
if(!a||!a.hasAttribute('download'))return;
var href=a.href||'';
if(href.indexOf('blob:')!==0&&href.indexOf('data:')!==0)return;
e.preventDefault();e.stopPropagation();
var name=a.getAttribute('download')||'';
if(!name){
var t=(a.getAttribute('aria-label')||a.title||a.textContent||'').trim();
var m=/[^\s\/\\]+\.[A-Za-z0-9]{1,10}/.exec(t);name=m?m[0]:'download';}
fetch(href).then(function(r){return r.blob();})
.then(function(blob){return handOff(blob,name);})
.catch(function(){
signal('MMDLERR:'+encodeURIComponent('附件读取失败，请重新点击下载'));});
},true);
// showSaveFilePicker: some save flows feature-detect this and
// never fall back to a download link; in a webview the native
// picker may not exist or may fail silently. Provide a handle
// that collects the writes and hands them to the host on close,
// landing in the same download directory as every other download.
if(!window.__mmPickerShim){
window.__mmPickerShim=true;
window.showSaveFilePicker=function(opts){
var name=(opts&&opts.suggestedName)||'download';
try{
if(name.indexOf('.')<0&&opts&&opts.types&&opts.types[0]&&
opts.types[0].accept){
var exts=Object.values(opts.types[0].accept)[0];
if(exts&&exts[0])name+=exts[0];}
}catch(e){}
var parts=[];
var handle={kind:'file',name:name,
createWritable:function(){return Promise.resolve({
write:function(data){
if(data&&data.type==='write')data=data.data;
if(typeof data==='string')parts.push(new Blob([data]));
else if(data instanceof Blob)parts.push(data);
else if(data instanceof ArrayBuffer||ArrayBuffer.isView(data))
parts.push(new Blob([data]));
else if(data)parts.push(new Blob([String(data)]));
return Promise.resolve();},
seek:function(){return Promise.resolve();},
truncate:function(){parts=[];return Promise.resolve();},
close:function(){return handOff(new Blob(parts),name);},
abort:function(){parts=[];return Promise.resolve();}
});},
getFile:function(){return Promise.resolve(new File(parts,name));},
queryPermission:function(){return Promise.resolve('granted');},
requestPermission:function(){return Promise.resolve('granted');}
};
return Promise.resolve(handle);
};}
})();}catch(e){}
"#;

/// Script that fills the chat input with `text` without sending it.
/// Handles both textarea and contenteditable composers; uses the native
/// value setter so React-based inputs register the change.
pub fn fill_skill_script(text: &str) -> String {
    let encoded = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"
(function () {{
  var text = {encoded};
  var el = document.querySelector('textarea') ||
           document.querySelector('[contenteditable="true"]');
  if (!el) return;
  el.focus();
  if (el.tagName === 'TEXTAREA' || el.tagName === 'INPUT') {{
    var proto = el.tagName === 'TEXTAREA'
      ? window.HTMLTextAreaElement.prototype
      : window.HTMLInputElement.prototype;
    var setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
    setter.call(el, text);
    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
    try {{ el.setSelectionRange(text.length, text.length); }} catch (e) {{}}
  }} else {{
    document.execCommand('selectAll', false, null);
    document.execCommand('insertText', false, text);
    try {{
      var sel = window.getSelection();
      if (sel) sel.collapseToEnd();
    }} catch (e) {{}}
  }}
}})();
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> InjectConfig<'static> {
        InjectConfig {
            account_id: "acct-test",
            quota_auto_read: true,
            shortcuts: Box::leak(Box::new(Shortcuts::default())),
            dark: true,
        }
    }


    #[test]
    fn script_is_versioned_stamped_and_idempotent() {
        let s = account_window_script(&cfg());
        // Version marker matches the host probe (single source).
        assert!(s.contains(&format!("window.__mmVersion=\"{}\"", INJECT_VERSION)));
        assert!(probe_expr().contains(INJECT_VERSION));
        assert!(probe_expr().contains("__mmScanQuota"));
        // Every signal carries the owning account id.
        assert!(s.contains("acct:MM_ACCT"));
        assert!(s.contains("\"acct-test\""));
        // Re-injection: same version no-ops, older version cleans up
        // its observer/timers/listeners before reinstalling.
        assert!(s.contains("if(window.__mmInstalled==="));
        assert!(s.contains("window.__mmCleanup"));
        assert!(s.contains("mmMo.disconnect()"));
        assert!(s.contains("removeEventListener('keydown',mmKeyH,true)"));
    }


    #[test]
    fn generated_script_is_valid_javascript() {
        // Render the real script and syntax-check it with node when
        // available (skips silently where node is absent).
        let script = account_window_script(&cfg());
        let path = std::env::temp_dir().join("mm-inject-check.js");
        std::fs::write(&path, &script).unwrap();
        match std::process::Command::new("node")
            .arg("--check")
            .arg(&path)
            .output()
        {
            Ok(out) => assert!(
                out.status.success(),
                "node --check failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ),
            Err(_) => eprintln!("node not available, skipping JS syntax check"),
        }
    }

    #[test]
    fn script_has_no_toolbar_and_keeps_unread() {
        // v0.12.1: toolbar removed at the user's request — no
        // injected DOM, no top padding, native page layout.
        let s = account_window_script(&cfg());
        assert!(!s.contains("mm-toolbar"), "不得创建工具条 DOM");
        assert!(!s.contains("mm-pill"), "不得创建工具条胶囊");
        assert!(!s.contains("MMTOOLBAR"), "不得有工具条信号");
        assert!(!s.contains("paddingTop"), "不得给页面加顶部 padding");
        assert!(!s.contains("__mmSetQuota"), "不得有工具条配额同步");
        assert!(s.contains("MMUNREAD:"));
        // v0.12.3: unread signal carries the title count, and the
        // check runs for background panes too (no document.hidden
        // early-return in unreadCheck) so reminders can fire.
        assert!(s.contains("parseInt(m[1],10)"), "未读信号须带标题计数");
        assert!(!s.contains("if(document.hidden)return;var title"), "后台账号也要检测未读");
        assert!(s.contains("#12141c"), "深色主题注入深色背景");
        assert!(s.contains("MMREADY"));
        assert!(s.contains("mmContentReady"), "就绪信号必须等真实内容");
        assert!(s.contains("readyState!=='complete'"), "必须等加载完成");
        assert!(s.contains("MMREADY:"), "页面背景色随就绪信号回传");
        assert!(s.contains("__mmSetBg"));
        assert!(s.contains("visibilitychange"));
    }

    #[test]
    fn v0122_quota_scan_is_bounded_and_layout_free() {
        let s = account_window_script(&cfg());
        // Refresh must not freeze long chats: no full-body innerText
        // (forced layout + full transcript string), text-node walk
        // with keyword prefilter and a hard time budget instead.
        assert!(!s.contains("body.innerText"), "禁止全文 innerText 扫描");
        assert!(!s.contains(".innerText"), "注入脚本不得用 innerText");
        assert!(s.contains("createTreeWalker"), "文本节点遍历");
        assert!(s.contains("NodeFilter.SHOW_TEXT"));
        assert!(s.contains("deadline=Date.now()+120"), "扫描时间预算上限");
        assert!(s.contains("tx.length>600"), "长文本节点跳过");
    }

    #[test]
    fn v0122_attachment_download_intercept() {
        let s = account_window_script(&cfg());
        // blob:/data: download clicks and the save picker are
        // intercepted and handed to the host; nothing else is.
        assert!(s.contains("__mmDlPending"), "附件分块暂存");
        assert!(s.contains("__mmDlChunk"), "宿主分块拉取入口");
        assert!(s.contains("MMDL:"), "附件下载信号");
        assert!(s.contains("MMDLERR:"), "附件失败信号不静默");
        assert!(s.contains("showSaveFilePicker"), "保存选择器兜底");
        assert!(s.contains("hasAttribute('download')"), "只拦截明确下载意图");
        assert!(s.contains("64*1024*1024"), "大小上限");
        // Interception must not swallow ordinary navigation/previews.
    }

    #[test]
    fn v0123_error_page_detection_and_reload_key() {
        let s = account_window_script(&cfg());
        // Conservative shape check mirrored in src/lib/pageError.ts:
        // short text + tiny DOM + no composer/input.
        assert!(s.contains("MMERROR"), "错误页信号");
        assert!(s.contains("MMPAGEOK"), "恢复信号");
        assert!(s.contains("tx.length<=200"), "错误页文本上限");
        assert!(s.contains("els<=60"), "错误页 DOM 上限");
        assert!(s.contains("textarea,[contenteditable=\"true\"],input"),
            "有输入框即正常页，聊天说出错了不误触发");
        assert!(s.contains("something went wrong"), "英文错误文案");
        // Ctrl+R / F5 inside the account page asks host to reload;
        // no toolbar DOM comes back with it.
        assert!(s.contains("MMKEY:reload"), "刷新快捷键信号");
        assert!(s.contains("k==='f5'"));
        assert!(!s.contains("mm-toolbar"), "工具条不得恢复");
    }

    #[test]
    fn v012_no_guessed_endpoints_dom_only() {
        let s = account_window_script(&cfg());
        // The guessed-endpoint probe is gone entirely: no network
        // calls, no candidate API paths, no api failure reason.
        // The only fetch is the clicked blob:/data: attachment
        // itself (v0.12.2); no network requests of its own.
        assert_eq!(s.matches("fetch(").count(), 1, "仅附件 blob 读取一处 fetch");
        assert!(s.contains("fetch(href)"), "fetch 只读被点击的附件");
        assert!(!s.contains("/api/"), "不得含猜测 API 路径");
        assert!(!s.contains("probeApis"));
        assert!(!s.contains("api-no-hit"), "新扫描不再产生 api-no-hit");
        assert!(!s.contains("MMQUOTA:api"));
        assert!(s.contains("MMQUOTA:page:"));
        assert!(s.contains("no-percent-on-page"), "诚实失败原因");
        assert!(s.contains("not-logged-in"));
    }

    #[test]
    fn v012_signal_queue_ack_and_config_push() {
        let s = account_window_script(&cfg());
        assert!(s.contains("__mmSignals"), "信号队列");
        assert!(s.contains("seq:++mmSeq"), "自增序号");
        assert!(s.contains("__mmAckSignals"), "宿主按序号清理");
        assert!(s.contains("__mmQuotaAck"), "quotaDone 只在宿主 ack 后置位");
        assert!(s.contains("__mmApplyConfig"), "设置推送入口");
        assert!(!s.contains("__mmSetQuota"), "工具条已移除，无配额同步入口");
        // Quota text never travels through document.title.
        assert!(!s.contains("document.title="), "不得用 title 传信号");
        assert!(!s.contains("__mmSignal="), "旧单槽信号已删除");
        // Scan status strings for host feedback.
        for status in ["'busy'", "'throttled'", "'disabled'", "'reported'"] {
            assert!(s.contains(status), "scan 状态 {status}");
        }
    }

    #[test]
    fn v012_dom_scan_caps_work() {
        let s = account_window_script(&cfg());
        assert!(!s.contains("mm-toolbar"));
        assert!(!s.contains("mm-pill"));
        assert!(!s.contains("bar.style.display"), "扫描不再隐藏工具条");
        // Per-line cap; v0.12.2 text-node walk with time budget
        // replaced the full-text tail scan.
        assert!(s.contains("slice(0,300)"), "逐行限长");
        assert!(s.contains("createTreeWalker"), "文本节点遍历");
        assert!(!s.contains(".innerText"), "禁止全文 innerText");
        // Mutation sampling caps + debounce.
        assert!(s.contains("checked<100"), "MO 采样上限");
        assert!(s.contains("childElementCount<=4"), "MO 不读大子树");
        assert!(!s.contains("inToolbar"));
        assert!(s.contains("clearTimeout(moTimer)"), "尾随 debounce");
        // Force-scan minimum interval.
        assert!(s.contains("now-lastScanAt<20000"), "force 扫描最小间隔 20s");
    }
}
