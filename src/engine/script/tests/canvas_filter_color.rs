//! End-to-end function ordering and state ownership, beyond native matrix tests.
use super::*;

fn check(script: &str) {
    let (dom, outcome) = execute_html(&format!(
        "<canvas width=8 height=8></canvas><output>no</output><script>{script}</script>"
    ));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "yes"
    );
}

#[test]
fn canvas_filter_color_chain_clamps_each_function_without_intermediate_byte_rounding() {
    check(
        r#"
        const ctx=document.querySelector('canvas').getContext('2d');
        ctx.filter='brightness(.5) brightness(2)';ctx.fillStyle='rgb(1 3 5)';ctx.fillRect(0,0,1,1);
        const precise=[...ctx.getImageData(0,0,1,1).data].join(',');
        ctx.filter='brightness(2) brightness(.5)';ctx.fillStyle='rgb(200 200 200)';ctx.fillRect(2,0,1,1);
        const clipped=[...ctx.getImageData(2,0,1,1).data].join(',');
        document.querySelector('output').textContent=precise==='1,3,5,255'&&clipped==='128,128,128,255'?'yes':precise+';'+clipped;
    "#,
    );
}

#[test]
fn canvas_filter_color_shadow_boundaries_keep_original_function_order() {
    check(
        r#"
        const ctx=document.querySelector('canvas').getContext('2d');ctx.fillStyle='red';
        ctx.filter='brightness(.5) drop-shadow(2px 0 blue)';ctx.fillRect(0,0,1,1);
        const before=[...ctx.getImageData(2,0,1,1).data].join(',');
        ctx.filter='drop-shadow(2px 0 blue) brightness(.5)';ctx.fillRect(0,2,1,1);
        const after=[...ctx.getImageData(2,2,1,1).data].join(',');
        document.querySelector('output').textContent=before==='0,0,255,255'&&after==='0,0,128,255'?'yes':before+';'+after;
    "#,
    );
}

#[test]
fn canvas_filter_color_chain_preserves_clip_transform_and_saved_function_state() {
    check(
        r#"
        const ctx=document.querySelector('canvas').getContext('2d');
        ctx.translate(2,1);ctx.beginPath();ctx.rect(0,0,1,3);ctx.clip();
        ctx.filter='invert(1) brightness(.5)';ctx.save();ctx.filter='none';ctx.restore();
        ctx.fillStyle='red';ctx.fillRect(0,0,4,4);
        const ink=[...ctx.getImageData(2,1,1,1).data].join(',');
        const outside=ctx.getImageData(3,1,1,1).data[3];
        document.querySelector('output').textContent=ink==='0,128,128,255'&&outside===0&&ctx.getTransform().e===2?'yes':ink;
    "#,
    );
}

#[test]
fn canvas_filter_color_wire_does_not_invoke_inherited_tojson_or_array_push() {
    check(
        r#"
        const ctx=document.querySelector('canvas').getContext('2d');
        ctx.filter='brightness(.5) contrast(2) hue-rotate(90deg)';ctx.fillStyle='red';
        const push=Array.prototype.push;let observed=0;
        Object.prototype.toJSON=function(){observed++;return this;};
        Array.prototype.push=function(...values){
            if(values[0]?.name==='brightness'||values[0]?.name==='contrast') observed++;
            return push.apply(this,values);
        };
        try{ctx.fillRect(0,0,1,1);}finally{delete Object.prototype.toJSON;Array.prototype.push=push;}
        const pixel=ctx.getImageData(0,0,1,1).data;
        document.querySelector('output').textContent=observed===0&&pixel[3]===255?'yes':String(observed);
    "#,
    );
}

/// Colour filters are applied to the pixels under a drawing only. A blur of nothing asks for the
/// layer as large as the canvas, which has to give the same pixels.
#[test]
fn a_colour_filter_on_part_of_a_canvas_matches_one_on_the_whole_canvas() {
    check(
        r#"
        const face=new OffscreenCanvas(40,40),f=face.getContext('2d');
        const shade=f.createLinearGradient(0,0,40,40);
        shade.addColorStop(0,'rgba(255,90,0,.3)');shade.addColorStop(1,'#08f');
        f.fillStyle=shade;f.fillRect(3,2,33,36);f.fillStyle='#fff';f.fillRect(11,12,9,5);
        const draws={
            scaled:c=>c.drawImage(face,20,10,50,45),
            part:c=>c.drawImage(face,5,6,20,22,12.5,3.25,41,37),
            natural:c=>c.drawImage(face,-9,50),
            small:c=>c.drawImage(face,40,40,9,9),
            turned:c=>{c.translate(70,20);c.rotate(.6);c.scale(1.3,.8);c.drawImage(face,0,0,40,40);},
            rectangle:c=>c.fillRect(7.5,60.25,80,20.5),
            outside:c=>c.drawImage(face,500,500,20,20),
            clipped:c=>{c.beginPath();c.arc(45,35,22,0,7);c.clip();c.drawImage(face,20,10,50,45);},
            itself:c=>c.drawImage(c.canvas,10,20,60,40),
        };
        const wrong=[];
        const paint=(draw,operator,filter,alpha)=>{
            const c=new OffscreenCanvas(110,90).getContext('2d',{alpha});
            c.fillStyle='rgba(30,120,60,.7)';c.fillRect(0,0,70,90);
            c.beginPath();c.moveTo(5,5);c.lineTo(100,80);c.stroke();
            c.globalCompositeOperation=operator;c.globalAlpha=.8;c.fillStyle='#c63';c.filter=filter;
            c.save();draw(c);c.restore();
            const kept=[c.globalAlpha.toFixed(1),c.imageSmoothingEnabled,c.getTransform().isIdentity,c.filter===filter];
            c.globalCompositeOperation='source-over';c.filter='none';c.fillRect(48,30,6,6);
            return [...c.getImageData(0,0,110,90).data,...kept].join();
        };
        const filter='grayscale(.85) brightness(.4)';
        for(const [name,draw] of Object.entries(draws))
            for(const operator of ['source-over','multiply','destination-out','lighter','copy'])
                for(const alpha of name==='scaled'?[true,false]:[true])
                    if(paint(draw,operator,filter,alpha)!==paint(draw,operator,filter+' blur(0px)',alpha))
                        wrong.push(name+' '+operator+' '+alpha);
        if(paint(draws.scaled,'source-over',filter,true)===paint(draws.scaled,'source-over','none',true))
            wrong.push('unfiltered');
        document.querySelector('output').textContent=wrong.length?wrong.join(';'):'yes';
    "#,
    );
}
