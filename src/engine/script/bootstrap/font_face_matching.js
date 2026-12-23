    const matchFontFaces = (set, shorthand, text) => {
        const faces=[], descriptors=[];
        for(const face of fontSet(set).faces) {
            const state=fontState(face),weight=fontWeight(state.descriptors.weight),
                italic=fontStyle(state.descriptors.style);
            if(weight===null||italic===null||!fontHost('fontFaceFamilyValid',state.descriptors.family))continue;
            faces.push(face);descriptors.push([state.descriptors.family,weight,italic,state.descriptors.unicodeRange]);
        }
        const indices=fontHost('fontFaceMatch',shorthand,descriptors,text);
        if(!indices)throw new DOMException('Invalid font shorthand','SyntaxError');
        // Syntax is validated even when there are no characters to draw.
        if(!text.length)return [];
        return indices.map(index=>faces[index]);
    };

    // Canvas text preparation performs ordinary font matching, even when no
    // DOM text uses that face. Font assignment alone must not start a download.
    // Reuse the same private loading algorithm as FontFaceSet.load(): drawing
    // uses fallback metrics now, then ready observes real completion/layout.
    // https://html.spec.whatwg.org/multipage/canvas.html#text-preparation-algorithm
    let preparedFontText = new Set(), preparedFontVersion = -1;
    const fontTextHas = Function.call.bind(Set.prototype.has);
    const fontTextAdd = Function.call.bind(Set.prototype.add);
    const prepareCanvasFontFaces = (shorthand, text) => {
        if (!text.length) return;
        syncFontFaces(documentFonts);
        if (!fontSet(documentFonts).faces.size) return;
        if (preparedFontVersion !== fontFacesVersion || preparedFontText.size >= 512) {
            preparedFontText = new Set();
            preparedFontVersion = fontFacesVersion;
        }
        const key = `${shorthand}\u001f${text}`;
        if (fontTextHas(preparedFontText, key)) return;
        for (const face of matchFontFaces(documentFonts, shorthand, text)) {
            if (fontState(face).status === 'unloaded') loadFontFace(face);
        }
        // Loading never returns a face to 'unloaded', so the same text needs no other face
        // until a face changes.
        if (preparedFontVersion === fontFacesVersion) fontTextAdd(preparedFontText, key);
    };
