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
    // Faces match a text by its characters, one at a time, so what is remembered for a font is
    // the characters already matched: new words spelled with them can need no other face.
    let preparedFonts = new Map(), preparedFontVersion = -1, preparedFontCharacters = 0;
    const preparedFontGet = Function.call.bind(Map.prototype.get);
    const preparedFontSet = Function.call.bind(Map.prototype.set);
    const fontCharacterHas = Function.call.bind(Set.prototype.has);
    const fontCharacterAdd = Function.call.bind(Set.prototype.add);
    const fontCharacterAt = Function.call.bind(String.prototype.codePointAt);
    const prepareCanvasFontFaces = (shorthand, text) => {
        if (!text.length) return;
        syncFontFaces(documentFonts);
        if (!fontSet(documentFonts).faces.size) return;
        if (preparedFontVersion !== fontFacesVersion || preparedFontCharacters >= 65536) {
            preparedFonts = new Map();
            preparedFontVersion = fontFacesVersion;
            preparedFontCharacters = 0;
        }
        const known = preparedFontGet(preparedFonts, shorthand) || new Set(), fresh = [];
        for (let index = 0; index < text.length; index++) {
            const character = fontCharacterAt(text, index);
            if (character > 0xffff) index++;
            if (!fontCharacterHas(known, character)) fresh[fresh.length] = character;
        }
        if (!fresh.length) return;
        for (const face of matchFontFaces(documentFonts, shorthand, text)) {
            if (fontState(face).status === 'unloaded') loadFontFace(face);
        }
        // Loading never returns a face to 'unloaded', so the same characters need no other
        // face until a face changes.
        if (preparedFontVersion !== fontFacesVersion) return;
        for (let index = 0; index < fresh.length; index++) fontCharacterAdd(known, fresh[index]);
        preparedFontCharacters += fresh.length + 1;
        preparedFontSet(preparedFonts, shorthand, known);
    };
