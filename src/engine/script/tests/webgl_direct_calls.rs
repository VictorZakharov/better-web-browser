//! Calls whose arguments have their IDL types skip the general method; the driver must not
//! be able to tell, and everything the general method decides must still be decided there.
use super::webgl_instancing::check;

const SETUP: &str = r#"
    const canvas=document.createElement('canvas');canvas.width=canvas.height=8;
    const gl=canvas.getContext(API);
    const assert=(value,message)=>{if(!value)throw Error(message)};
    const throws=(action,message)=>{try{action()}catch(error){assert(error instanceof TypeError,message);return}throw Error(message)};
    const program=gl.createProgram();
    for(const [kind,source] of [[gl.VERTEX_SHADER,'attribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}'],
        [gl.FRAGMENT_SHADER,`precision highp float;uniform vec4 color;uniform vec2 pair;uniform mat4 matrix;uniform ivec3 counts;
            void main(){gl_FragColor=matrix*color+vec4(pair,float(counts.x+counts.y+counts.z),0.);}`]]){
        const shader=gl.createShader(kind);gl.shaderSource(shader,source);gl.compileShader(shader);gl.attachShader(program,shader);}
    gl.linkProgram(program);assert(gl.getProgramParameter(program,gl.LINK_STATUS),gl.getProgramInfoLog(program));
    // A call of the general method opens the packet that direct calls continue.
    const open=()=>gl.pixelStorei(gl.UNPACK_ALIGNMENT,4);
    const location=Object.fromEntries(['color','pair','matrix','counts'].map(name=>[name,gl.getUniformLocation(program,name)]));
"#;

fn check_both(source: &str) {
    for api in ["webgl", "webgl2"] {
        check(&format!(
            "{}{source};document.querySelector('output').textContent='pass';",
            SETUP.replace("API", &format!("'{api}'"))
        ));
    }
}

#[test]
fn direct_calls_set_the_same_state_as_converted_ones() {
    check_both(
        r#"
        const buffer=gl.createBuffer(),texture=gl.createTexture(),framebuffer=gl.createFramebuffer(),renderbuffer=gl.createRenderbuffer();
        const cases=[
            [()=>[gl.VIEWPORT],'viewport',[1,2,3,4]],[()=>[gl.SCISSOR_BOX],'scissor',[-1,0,5,6]],
            [()=>[gl.COLOR_CLEAR_VALUE],'clearColor',[.1,.2,.3,1]],[()=>[gl.BLEND_COLOR],'blendColor',[.4,.3,.2,.1]],
            [()=>[gl.DEPTH_RANGE],'depthRange',[.25,.75]],[()=>[gl.POLYGON_OFFSET_FACTOR,gl.POLYGON_OFFSET_UNITS],'polygonOffset',[-1.5,2]],
            [()=>[gl.COLOR_WRITEMASK],'colorMask',[true,false,true,false]],[()=>[gl.DEPTH_WRITEMASK],'depthMask',[false]],
            [()=>[gl.DEPTH_FUNC],'depthFunc',[gl.GEQUAL]],[()=>[gl.CULL_FACE_MODE],'cullFace',[gl.FRONT]],[()=>[gl.FRONT_FACE],'frontFace',[gl.CW]],
            [()=>[gl.BLEND_SRC_RGB,gl.BLEND_DST_RGB,gl.BLEND_SRC_ALPHA,gl.BLEND_DST_ALPHA],'blendFunc',[gl.ONE,gl.SRC_ALPHA]],
            [()=>[gl.BLEND_SRC_RGB,gl.BLEND_DST_RGB,gl.BLEND_SRC_ALPHA,gl.BLEND_DST_ALPHA],'blendFuncSeparate',[gl.ZERO,gl.ONE,gl.DST_COLOR,gl.SRC_COLOR]],
            [()=>[gl.STENCIL_FUNC,gl.STENCIL_REF,gl.STENCIL_VALUE_MASK],'stencilFunc',[gl.LESS,3,0xffffffff]],
            [()=>[gl.STENCIL_WRITEMASK],'stencilMask',[0x7fffffff]],[()=>[gl.ACTIVE_TEXTURE],'activeTexture',[gl.TEXTURE3]],
            [()=>[gl.BLEND],'enable',[gl.BLEND]],[()=>[gl.BLEND],'disable',[gl.BLEND]]];
        const read=names=>names.map(name=>{const value=gl.getParameter(name);return value?.length===undefined?value:[...value]}).join();
        for(const [names,method,values] of cases){
            const start=read(names());
            open();gl[method](...values);const direct=read(names());
            // An extra argument is ignored, but only the general method knows that.
            gl[method](...values,0);const general=read(names());
            assert(direct===general,[method,start,direct,general].join(' | '));
        }
        for(const [method,target,name,object] of [['bindBuffer',gl.ARRAY_BUFFER,gl.ARRAY_BUFFER_BINDING,buffer],
            ['bindTexture',gl.TEXTURE_2D,gl.TEXTURE_BINDING_2D,texture],['bindFramebuffer',gl.FRAMEBUFFER,gl.FRAMEBUFFER_BINDING,framebuffer],
            ['bindRenderbuffer',gl.RENDERBUFFER,gl.RENDERBUFFER_BINDING,renderbuffer]]){
            open();gl[method](target,object);assert(gl.getParameter(name)===object,method);
            open();gl[method](target,null);assert(gl.getParameter(name)===null,method+' null');
        }
        open();gl.useProgram(program);assert(gl.getParameter(gl.CURRENT_PROGRAM)===program,'program');
        const identity=new Float32Array(16).map((_,index)=>index/7);
        open();gl.uniform4f(location.color,.1,.2,.3,.4);gl.uniform2fv(location.pair,new Float32Array([.6,.7]));
        gl.uniformMatrix4fv(location.matrix,false,identity);gl.uniform3i(location.counts,-1,2,3);
        assert(String(gl.getUniform(program,location.color))===String(new Float32Array([.1,.2,.3,.4])),'vector');
        assert(String(gl.getUniform(program,location.pair))===String(new Float32Array([.6,.7])),'list');
        assert(String(gl.getUniform(program,location.matrix))===String(identity),'matrix');
        assert(String(gl.getUniform(program,location.counts))==='-1,2,3','integers');
        gl.bindBuffer(gl.ARRAY_BUFFER,buffer);open();gl.enableVertexAttribArray(0);gl.vertexAttribPointer(0,2,gl.FLOAT,false,8,4);
        assert(gl.getVertexAttrib(0,gl.VERTEX_ATTRIB_ARRAY_ENABLED)&&gl.getVertexAttrib(0,gl.VERTEX_ATTRIB_ARRAY_STRIDE)===8&&
            gl.getVertexAttribOffset(0,gl.VERTEX_ATTRIB_ARRAY_POINTER)===4,'attribute');
        assert(gl.getError()===0,'no errors');
    "#,
    );
}

#[test]
fn conversions_mistakes_and_loss_keep_the_general_method() {
    check_both(
        r#"
        const other=document.createElement('canvas').getContext(gl instanceof WebGLRenderingContext?'webgl':'webgl2');
        gl.useProgram(program);open();
        gl.viewport('1',{valueOf:()=>2},3.9,true);assert(String([...gl.getParameter(gl.VIEWPORT)])==='1,2,3,1','converted');
        open();gl.viewport(2**32+5,0,1,1);assert(gl.getParameter(gl.VIEWPORT)[0]===5,'wrapped');
        open();throws(()=>gl.viewport(1,2,3),'missing argument');
        open();throws(()=>gl.bindBuffer(gl.ARRAY_BUFFER,gl.createTexture()),'another type');
        open();throws(()=>gl.enable.call({},gl.BLEND),'another receiver');
        const deleted=gl.createBuffer();gl.bindBuffer(gl.ARRAY_BUFFER,deleted);gl.deleteBuffer(deleted);
        assert(gl.getError()===0,'clean');
        open();gl.bindBuffer(gl.ARRAY_BUFFER,other.createBuffer());assert(gl.getError()===gl.INVALID_OPERATION,'another context');
        open();gl.uniform4f(null,1,2,3,4);assert(gl.getError()===0,'null location is ignored');
        open();gl.uniform4fv(location.color,new Float32Array(3));assert(gl.getError()===gl.INVALID_VALUE,'short list');
        open();gl.enable(0x1234);assert(gl.getError()===gl.INVALID_ENUM,'unknown capability');
        // More calls than a packet holds, in order.
        for(let index=0;index<1000;index++)gl.uniform2f(location.pair,index,index+.5);
        assert(String(gl.getUniform(program,location.pair))==='999,999.5','order across packets');
        for(const name of ['enable','drawArrays','uniform4fv','bindTexture'])
            assert(gl[name].name===name&&gl[name].length===WebGLRenderingContext.prototype[name].length,'reflection');
        gl.clearColor(1,0,0,1);gl.clear(gl.COLOR_BUFFER_BIT);
        const copy=document.createElement('canvas').getContext('2d');copy.drawImage(canvas,0,0);
        assert(copy.getImageData(1,1,1,1).data[0]===255,'a direct clear reaches the canvas');
        const loss=gl.getExtension('WEBGL_lose_context');open();loss.loseContext();
        gl.viewport(1,1,1,1);gl.drawArrays(gl.POINTS,0,1);assert(gl.isContextLost(),'lost');
    "#,
    );
}
