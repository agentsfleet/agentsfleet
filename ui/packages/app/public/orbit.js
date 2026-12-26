// One local game for the app and the design reference. Mounting starts the animation.
(() => {
'use strict';
const STARTING_LIVES = 3;
function orbitMarkup() {
  return `<section class="orbit-preview" aria-label="Orbit game">
    <header class="orbit-hud"><h2>Orbit</h2><dl>
      <div><dt>Score</dt><dd data-points>00000</dd></div><div><dt>Best</dt><dd data-best>00000</dd></div><div><dt>Lives</dt><dd class="orbit-lives"><span class="sr-only" data-lives></span>${'<i aria-hidden="true"></i>'.repeat(STARTING_LIVES)}</dd></div>
    </dl></header>
    <canvas tabindex="0" aria-label="Orbit court. Move the paddle to return the ball and collect the gold star." aria-describedby="orbit-keys">Orbit paddle game</canvas>
    <p class="orbit-hint" role="status">Ready to serve</p>
    <div class="orbit-toolbar" id="orbit-keys">
      <button type="button" data-game="left" aria-label="Move left" aria-keyshortcuts="ArrowLeft A"><kbd>←</kbd></button><button type="button" data-game="right" aria-label="Move right" aria-keyshortcuts="ArrowRight D"><kbd>→</kbd></button>
      <button type="button" data-game="serve" aria-keyshortcuts="Space"><kbd aria-hidden="true">Space</kbd> Serve</button><button type="button" data-game="restart" aria-keyshortcuts="R"><kbd aria-hidden="true">R</kbd> Restart</button>
      <button type="button" data-game="sound" aria-keyshortcuts="S" aria-pressed="false"><kbd aria-hidden="true">S</kbd> Sound off</button><button type="button" data-game="quit" aria-keyshortcuts="Q"><kbd aria-hidden="true">Q</kbd> Quit</button>
    </div></section>`;
}
const {orbitBackdrop, drawOrbitCourt, orbitStars, launchDuration} = window.orbitCourt;
// Predict one CLI tick so the browser can draw the flight right up to a contact.
function nextOrbitStep(game) {
  if(!game.playing)return game;
  const reflect=x=>x<0?-x:x>30?60-x:x;
  const proposed=game.x+game.dx, x=reflect(proposed), y=game.y+game.dy;
  const next={x,y,dx:x===proposed?game.dx:-game.dx,dy:game.dy,contact:null,contactX:null};
  if(y===0){next.dy=1;next.contact='ceiling';}
  if(game.dy===1 && y===6){
    const mid=reflect(game.x+game.dx/2);
    for(const contact of [mid,x]){
      const offset=contact-game.paddle;
      if(offset < -0.5 || offset > 4.5)continue;
      next.dx=(Math.min(4,Math.round(offset))-2)/2;
      next.dy=-1;next.contact='paddle';next.contactX=contact;
      break;
    }
  }
  return next;
}
function soundControls(button){
  let sound=false,audio;
  function chime(hz){
    if(!sound || !audio || audio.state!=='running')return;
    const oscillator=audio.createOscillator(), gain=audio.createGain(), t=audio.currentTime;
    oscillator.frequency.value=hz;gain.gain.setValueAtTime(0.045,t);gain.gain.exponentialRampToValueAtTime(0.001,t+0.09);
    oscillator.connect(gain);gain.connect(audio.destination);oscillator.start(t);oscillator.stop(t+0.1);
  }
  function toggleSound(){
      const Audio=window.AudioContext;
      sound=!sound;
      if(sound){audio ||= new Audio();audio.resume().then(()=>chime(440)).catch(()=>{});}
      button.setAttribute('aria-pressed',String(sound));button.innerHTML='<kbd aria-hidden="true">S</kbd> Sound '+(sound?'on':'off');
    }
  return {chime,toggleSound,closeAudio:()=>{if(audio)void audio.close();}};
}

function bindControls(root,canvas,act,opts){
  const bindings={ArrowLeft:'left',a:'left',ArrowRight:'right',d:'right',' ':'serve',r:'restart',s:'sound',q:'quit'};
  canvas.addEventListener('keydown',e=>{
    if(e.altKey || e.ctrlKey || e.metaKey)return;
    const action=bindings[e.key.length===1?e.key.toLowerCase():e.key];if(!action)return;
    e.preventDefault();if(!e.repeat || action==='left' || action==='right')act(action);
  },opts);
  root.addEventListener('click',e=>{const button=e.target.closest('[data-game]');if(button){act(button.dataset.game);if(canvas.isConnected)canvas.focus({preventScroll:true});}},opts);
}

function scoreboard(root) {
  const $ = selector => root.querySelector(selector);
  const scoreLabel=$('[data-points]'),highScore=$('[data-best]'),lives=$('[data-lives]'),serve=$('[data-game=serve]');
  const pips=root.querySelectorAll('.orbit-lives i');
  let best=0;
  return function showScore(game) {
    best=Math.max(game.score,best);
    scoreLabel.textContent=String(game.score).padStart(5,'0');
    highScore.textContent=String(best).padStart(5,'0');
    lives.textContent=game.lives;
    serve.disabled=game.playing || game.lives===0;
    pips.forEach((pip,i)=>pip.classList.toggle('spent',i>=game.lives));
  };
}

function startRound(stage) {
  stage.innerHTML = orbitMarkup();
  const $ = (selector, parent = stage) => parent.querySelector(selector);
  const root=$('.orbit-preview'),canvas=$('canvas',root),hint=$('.orbit-hint',root);
  const showScore = scoreboard(root);
  let size=canvas.getBoundingClientRect();
  const controls=new AbortController(),opts={signal:controls.signal};
  const reduced=matchMedia('(prefers-reduced-motion: reduce)'),backdrop=orbitBackdrop();
  let game,next,last,frame=0,previous=0,opening=null,effects=[];
  const {chime, toggleSound, closeAudio} = soundControls($('[data-game=sound]',root));
  const tickMs=()=>[135,115,95,80][Math.min(3,Math.floor(game.returns/4))];
  function announce(text,tone='') {
    if(hint.textContent!==text)hint.textContent=text;
    hint.dataset.tone=tone;
  }
  function flash(kind,x,y,at) {
    if(!reduced.matches)effects.push({kind,x,y,at,duration:kind==='star'?340:180});
  }
  function tick(t) {
    last=game;
    game={...game,...next};
    if(game.y>=8){
      game.lives--;game.streak=0;game.playing=false;game.x=15;game.y=3;game.contact=null;game.contactX=null;
      effects=[];announce(game.lives?'Missed · Serve again':'Game over · Restart to play','miss');chime(160);showScore(game);
      if(!game.lives)stage.dispatchEvent(new CustomEvent("orbit-over",{detail:game.score}));
    } else if(game.contact==='paddle'){
      game.returns++;game.streak++;const points=10*game.streak;game.score+=points;
      flash('paddle',game.contactX,6,t);announce('Rally ×'+game.streak+' · +'+points,'return');chime(330);showScore(game);
    } else if(game.contact==='ceiling'){
      flash('ceiling',game.x,0,t);
    } else if(Math.round(game.x)===orbitStars[game.target][0] && game.y===orbitStars[game.target][1]){
      const [x,y]=orbitStars[game.target];flash('star',x,y,t);
      game.target=(game.target+1)%orbitStars.length;game.score+=50;announce('Star collected · +50','star');chime(780);showScore(game);
    }
    next=nextOrbitStep(game);
  }
  function paint(t=performance.now()) {
    if(document.hidden)return;
    let age=opening===null?null:Math.max(0,t-opening);
    if(reduced.matches || age>=launchDuration){opening=null;age=null;}
    effects=effects.filter(fx=>t-fx.at<fx.duration);
    const fraction=game.playing && !reduced.matches?Math.max(0,Math.min(1,(t-previous)/tickMs())):0;
    drawOrbitCourt(canvas,backdrop,game,{size,next,last,fraction,now:t,effects,motion:!reduced.matches,opening:age});
    if(!frame && (game.playing || opening!==null))frame=requestAnimationFrame(draw);
  }
  function draw(t) {
    frame=0;
    if(document.hidden)return;
    const due=game.playing && t-previous>=tickMs();
    if(due){previous=t;tick(t);}
    if(due || !reduced.matches)paint(t);
    else if(game.playing)frame=requestAnimationFrame(draw);
  }
  function reset(){
    game={x:15,y:5,paddle:13,dx:1,dy:-1,lives:STARTING_LIVES,target:0,score:0,returns:0,streak:0,playing:false,contact:'serve',contactX:null};
    effects=[];next=game;last=game;previous=performance.now();
    opening=reduced.matches?null:previous;announce('Ready to serve');showScore(game);paint();
  }
  function act(action){
    if(action==='quit'){
      stage.stop();
      stage.innerHTML='<p class="terminal-summary">Orbit closed.</p><button type="button" class="secondary" id="orbit-replay">Play again</button>';
      const replay=$('#orbit-replay');replay.onclick=()=>startRound(stage);replay.focus();return;
    }
    if(action==='restart'){reset();return;}
    if(action==='sound'){
      toggleSound();return;
    }
    if(!game.lives)return;
    if(action==='serve' && !game.playing){
      if(game.lives===STARTING_LIVES)stage.dispatchEvent(new Event("orbit-start"));
      opening=null;game.playing=true;game.dx=1;game.dy=-1;last={...game};previous=performance.now();announce('In play');showScore(game);
    } else if(action==='left' || action==='right'){
      game.paddle=Math.max(0,Math.min(26,game.paddle+(action==='left'?-1:1)));
      if(!game.playing && game.lives===STARTING_LIVES)game.x=game.paddle+2;
    }
    next=nextOrbitStep(game);paint();
  }
  bindControls(root,canvas,act,opts);
  reduced.addEventListener('change',()=>{if(reduced.matches){opening=null;effects=[];}paint();},opts);
  document.addEventListener('visibilitychange',()=>{
    cancelAnimationFrame(frame);frame=0;previous=performance.now();opening=null;effects=[];
    if(!document.hidden)paint();
  },opts);
  const observer=new ResizeObserver(([entry])=>{
    size=entry.contentRect;
    paint();
  });
  observer.observe(canvas);
  stage.stop=()=>{cancelAnimationFrame(frame);controls.abort();observer.disconnect();closeAudio();};
  reset();
  canvas.focus({preventScroll:true});
}


customElements.define('fleet-orbit', class extends HTMLElement {
  connectedCallback() { startRound(this); }
  disconnectedCallback() { this.stop(); }
});
})();
