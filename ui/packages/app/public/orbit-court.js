// Both the file-based review and the app load this classic script before the game controller.
window.orbitCourt = (() => {
'use strict';
const orbitField = {left:24, top:15, right:936, bottom:417};
const orbitCellWidth = (orbitField.right - orbitField.left) / 31;
const orbitCellHeight = (orbitField.bottom - orbitField.top) / 8;
const orbitX = x => orbitField.left + (x + 0.5) * orbitCellWidth;
const orbitY = y => orbitField.top + (y + 0.5) * orbitCellHeight;
const orbitPaddleTop = orbitY(6) + 0.85 * orbitCellHeight;

// Keep the scenery on a coarse pixel grid. Only the moving sprites need repainting.
function orbitBackdrop() {
  const surface = document.createElement('canvas');
  surface.width = 320;
  surface.height = 144;
  const g = surface.getContext('2d');
  const rect = (x,y,w,h,color) => {g.fillStyle=color; g.fillRect(x,y,w,h);};
  rect(0,0,320,144,'#192032');
  function brick(x,y,w,h,copper) {
    rect(x+1,y,w-1,h-1,copper?'#925841':'#405268');
    rect(x+1,y,w-1,1,copper?'#d09a68':'#8090a2');
    rect(x+1,y+h-2,w-2,1,copper?'#593b38':'#29374e');
  }
  for(let x=0;x<320;x+=16) {brick(x,0,16,5,true);brick(x,139,16,5,false);}
  for(let y=5,row=0;y<139;y+=8,row++) {
    const h=Math.min(8,139-y);
    brick(0,y,8,h,row%5===3);brick(312,y,8,h,row%5===3);
  }
  rect(8,5,304,134,'#10182b');
  const sky=g.createLinearGradient(0,5,0,139);
  sky.addColorStop(0,'#1d1b36');sky.addColorStop(0.62,'#101a2d');sky.addColorStop(1,'#11283a');
  g.fillStyle=sky;g.fillRect(8,5,304,134);
  for(let i=0;i<61;i++) {
    const x=12+(i*97)%294, y=9+(i*i*7+i*13)%104;
    rect(x,y,1,1,i%5===0?'#58647e':'#344055');
  }
  // Six stepped bands and a broken ring keep the planet behind the playable star.
  const bands=['#424361','#454562','#42415f','#3b3b57','#30334f','#292e48'];
  for(let y=-13;y<=13;y++) {
    const half=Math.floor(Math.sqrt(169-y*y));
    rect(53-half,36+y,2*half+1,1,bands[Math.min(5,Math.floor((y+13)/5))]);
  }
  for(let x=-22;x<=22;x++) {
    const y=Math.round(0.30*x);
    if(x < -12 || x > 12) rect(53+x,36-y-2,1,1,'#46435d');
    rect(53+x,36-y+2,1,1,'#605771');
  }
  for(let y=106;y<139;y+=8)for(let x=12;x<310;x+=12)rect(x,y,1,1,'#284052');
  rect(8,5,304,1,'#b47f60');rect(8,138,304,1,'#638898');
  return surface;
}
function orbitBallPoint(state, radius) {
  const x=orbitX(state.contactX ?? state.x);
  if(state.contact==='ceiling') return {x,y:orbitField.top+radius};
  if(state.contact==='serve' || state.contact==='paddle' || (state.y===6 && state.dy===1)) return {x,y:orbitPaddleTop-radius};
  return {x,y:state.y>=7 ? orbitField.bottom-radius : orbitY(state.y)};
}
function drawOrbitCourt(canvas, backdrop, game, scene) {
  const {width:displayWidth,height:displayHeight}=scene.size;
  const width=Math.round(displayWidth*devicePixelRatio),height=Math.round(displayHeight*devicePixelRatio);
  if(!width || !height)return;
  if(canvas.width!==width || canvas.height!==height){canvas.width=width;canvas.height=height;}
  const g=canvas.getContext('2d');
  g.setTransform(width/960,0,0,height/432,0,0);
  g.imageSmoothingEnabled=false;
  g.drawImage(backdrop,0,0,960,432);
  const rect=(x,y,w,h,color)=>{g.fillStyle=color;g.fillRect(Math.round(x),Math.round(y),w,h);};
  const {left,top,right,bottom}=orbitField;
  if(scene.opening!==null)drawOrbitLaunch(g,scene.opening,left,top,right-left,bottom-top);
  const unit=Math.max(3,Math.ceil(1200/displayWidth)),radius=3*unit;
  const [starX,starY]=orbitStars[game.target], sx=orbitX(starX), sy=orbitY(starY);
  const su=Math.max(3,Math.round(radius/2.2));
  rect(sx-su,sy-4*su,2*su,8*su,'#e5a246');rect(sx-4*su,sy-su,8*su,2*su,'#edac50');
  rect(sx-2*su,sy-2*su,4*su,4*su,'#ffce69');rect(sx-su,sy-su,2*su,2*su,'#fff3be');
  const paddleX=left+game.paddle*orbitCellWidth+3, paddleW=5*orbitCellWidth-6;
  rect(paddleX,orbitPaddleTop+3,paddleW,8,'#e46594');
  rect(paddleX+3,orbitPaddleTop,paddleW-6,4,'#ffd3e7');
  rect(paddleX+3,orbitPaddleTop+11,paddleW-6,3,'#7f375f');
  for(const end of [paddleX,paddleX+paddleW-9])rect(end,orbitPaddleTop+3,9,8,'#ffa9cd');

  const from=orbitBallPoint(game,radius), to=orbitBallPoint(scene.next,radius);
  const mix=(a,b,t)=>({x:a.x+(b.x-a.x)*t,y:a.y+(b.y-a.y)*t});
  const ball=mix(from,to,scene.fraction);
  const missing=game.playing && game.dy===1 && (game.y>=6 || (scene.next.y===6 && scene.next.contact!=='paddle' && scene.fraction>0.5));
  g.save();g.beginPath();g.rect(left,top,right-left,bottom-top);g.clip();
  if(scene.motion && game.playing) {
    const previous=orbitBallPoint(scene.last,radius);
    for(const [offset,size,color] of [[0.58,unit,missing?'#885052':'#345b68'],[0.32,unit*1.5,missing?'#d97461':'#4ba8a4']]) {
      const t=scene.fraction-offset;
      const p=t>=0?mix(from,to,t):mix(previous,from,1+t);
      rect(p.x-size,p.y-size,2*size,2*size,color);
    }
  }
  for(const fx of scene.effects) {
    const age=(scene.now-fx.at)/fx.duration;
    const cx=orbitX(fx.x),cy=fx.kind==='star'?orbitY(fx.y):fx.kind==='paddle'?orbitPaddleTop:top+1;
    g.globalAlpha=Math.max(0,1-age);
    if(fx.kind==='star') {
      for(let i=0;i<8;i++) {
        const a=i*Math.PI/4, d=radius*(1.7+3*age), size=Math.max(2,unit*(1-age/2));
        rect(cx+Math.cos(a)*d-size,cy+Math.sin(a)*d-size,2*size,2*size,i%2?'#f5ad50':'#fff2b1');
      }
    } else {
      const spread=radius*(1.2+2*age), side=fx.kind==='paddle'?-1:1;
      rect(cx-spread,cy-2,2*spread,4,'#eaf9d4');
      for(const sign of [-1,1])rect(cx+sign*spread,cy+side*(5+age*12),unit,unit,'#ffcd81');
    }
  }
  g.globalAlpha=1;
  const u=unit, bx=Math.round(ball.x),by=Math.round(ball.y);
  const hull=missing?'#ff9471':'#76f1d4', dark=missing?'#bd574d':'#338c91';
  rect(bx-3*u,by-2*u,6*u,4*u,dark);rect(bx-2*u,by-3*u,4*u,6*u,hull);
  rect(bx-3*u,by-u,6*u,2*u,hull);rect(bx-u,by-2*u,2*u,u,missing?'#ffe0bd':'#effff4');
  g.restore();
}

// Keep the timeline in sync with cli/src/commands/pet/orbit-launch.ts.
const SHOTS = [
  { from: [0.18, 0.89], hit: [0, 0.32], bend: -0.045, delay: 0.02, flight: 0.4, push: [1, 0] },
  { from: [0.42, 0.92], hit: [0.6, 0], bend: 0.09, delay: 0.16, flight: 0.47, push: [0, 1] },
  { from: [0.63, 0.86], hit: [1, 0.55], bend: -0.12, delay: 0.06, flight: 0.49, push: [-1, 0] },
  { from: [0.77, 0.27], hit: [0.34, 1], bend: -0.04, delay: 0.39, flight: 0.42, push: [0, -1] }
];
const AFTERGLOW = 0.88;
const ORBIT_LAUNCH_MS = { fast: 1750, slow: 2800 };
const ORBIT_OPENING_SPEED = "slow";
function orbitLaunchFrame(elapsedMs, speed) {
  const elapsed = elapsedMs / (1000 * (ORBIT_LAUNCH_MS[speed] / ORBIT_LAUNCH_MS.fast));
  const sparks = [];
  const chips = [];
  const hits = [];
  for (const [color, shot] of SHOTS.entries()) {
    const age = elapsed - shot.delay - shot.flight;
    if (age >= AFTERGLOW)
      continue;
    if (elapsed < shot.delay) {
      if (shot.delay - elapsed < 0.12) {
        const [x, y] = shot.from;
        sparks.push({ x, y, tailX: x, tailY: y + 0.022, color: 0, brightness: 0.65 });
      }
      continue;
    }
    if (age < 0) {
      const flight = Math.max(0, 1 + age / shot.flight);
      const head = rocketPosition(shot, flight);
      const tail = rocketPosition(shot, Math.max(0, flight - 0.16));
      sparks.push({ ...head, tailX: tail.x, tailY: tail.y, color, brightness: 1 });
      for (let n = 1;n <= 5; n++) {
        const cinder = rocketPosition(shot, Math.max(0, flight - 0.045 * n));
        const x = cinder.x + (n % 2 === 0 ? 1 : -1) * n * 0.004;
        const y = cinder.y + n * 0.019;
        sparks.push({ x, y, tailX: x - 0.009, tailY: y + 0.018, color: 0, brightness: 0.67 - n * 0.09 });
      }
      continue;
    }
    addImpact({ sparks, chips, hits }, shot, age, color);
  }
  return { sparks, chips, hits };
}
function addImpact({ sparks, chips, hits }, shot, age, color) {
  const [hitX, hitY] = shot.hit;
  const [pushX, pushY] = shot.push;
  const progress = age / AFTERGLOW;
  const glow = 1 - progress;
  hits.push({ x: hitX, y: hitY, color, brightness: glow * glow });
  for (let n = 0;n < 17; n++) {
    const tangent = Math.sin(n * 2.4);
    const speed = 0.09 + n % 5 * 0.045;
    const dx = pushX * speed - pushY * tangent * 0.27;
    const dy = pushY * speed * 1.6 + pushX * tangent * 0.39;
    const tail = Math.max(0, age - 0.13);
    sparks.push({
      x: hitX + dx * age,
      y: hitY + dy * age + 0.43 * age * age,
      tailX: hitX + dx * tail,
      tailY: hitY + dy * tail + 0.43 * tail * tail,
      color: n % 4 === 0 ? 0 : color,
      brightness: glow
    });
  }
  for (let n = 0;n < 6; n++) {
    const tangent = Math.sin((n + 1) * 2.4);
    const drift = 0.09 + n * 0.021;
    chips.push({
      x: hitX + (pushX * drift - pushY * tangent * 0.14) * age,
      y: hitY + (pushY * drift - 0.19 + pushX * tangent * 0.2) * age + 1.15 * age * age,
      rotation: tangent * (0.5 + age * 14),
      brightness: glow
    });
  }
}
function rocketPosition(shot, progress) {
  const distance = progress * (0.55 + 0.45 * progress);
  const bend = Math.sin(Math.PI * distance) * shot.bend;
  const [startX, startY] = shot.from;
  const [hitX, hitY] = shot.hit;
  return {
    x: startX + (hitX - startX) * distance + bend,
    y: startY + (hitY - startY) * distance + bend * 0.5
  };
}

function drawOrbitLaunch(g, elapsed, left, top, width, height) {
  const {sparks, chips, hits} = orbitLaunchFrame(elapsed, ORBIT_OPENING_SPEED);
  const colors = ['#ffba5b', '#75fad9', '#abb1ff', '#ff8262'];
  const xAt = x => left + x * width;
  const yAt = y => top + y * height;
  g.save();
  for (const hit of hits) {
    const x = xAt(hit.x), y = yAt(hit.y);
    const radius = 22 * hit.brightness;
    g.globalAlpha = hit.brightness;
    g.fillStyle = '#493231';
    g.fillRect(x - radius, y - radius, 2 * radius, 2 * radius);
    g.fillStyle = colors[hit.color];
    g.fillRect(x - radius, y - 1.5, 2 * radius, 3);
    g.fillRect(x - 1.5, y - radius, 3, 2 * radius);
  }
  g.beginPath(); g.rect(left, top, width, height); g.clip();
  for (const spark of sparks) {
    const tipX = xAt(spark.x), tipY = yAt(spark.y);
    g.globalAlpha = spark.brightness * 0.35;
    g.strokeStyle = colors[spark.color];
    g.lineWidth = 8;
    g.lineCap = 'round';
    g.beginPath();
    g.moveTo(xAt(spark.tailX), yAt(spark.tailY));
    g.lineTo(tipX, tipY);
    g.stroke();
    g.globalAlpha = spark.brightness;
    g.lineWidth = 3;
    g.stroke();
    g.fillStyle = spark.brightness > 0.58 ? '#e1fff6' : colors[spark.color];
    g.fillRect(tipX - 2, tipY - 2, 4, 4);
  }
  for (const chip of chips) {
    g.save();
    g.globalAlpha = chip.brightness;
    g.translate(xAt(chip.x), yAt(chip.y));
    g.rotate(chip.rotation);
    g.fillStyle = '#53677d';
    g.fillRect(-6, -4, 12, 8);
    g.fillStyle = '#aa724a';
    g.fillRect(-6, -4, 10, 2);
    g.restore();
  }
  g.restore();
}
const orbitStars=[[19,1],[8,3],[27,2],[15,4]];
return {orbitBackdrop, drawOrbitCourt, orbitStars, launchDuration: ORBIT_LAUNCH_MS[ORBIT_OPENING_SPEED]};
})();
