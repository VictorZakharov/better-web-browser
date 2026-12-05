    // ARIAMixin on Element: `role` and the string-valued `aria-*` attributes reflect as
    // nullable DOMString properties. Pages such as MDN's table of contents set
    // `link.ariaCurrent = 'true'` and style `[aria-current]`.
    // https://w3c.github.io/aria/#ARIAMixin
    // Element-reference properties (`ariaActiveDescendantElement` and friends) are not here.
    const ariaReflections = [
        ['role', 'role'],
        ['ariaAtomic', 'aria-atomic'], ['ariaAutoComplete', 'aria-autocomplete'],
        ['ariaBrailleLabel', 'aria-braillelabel'],
        ['ariaBrailleRoleDescription', 'aria-brailleroledescription'],
        ['ariaBusy', 'aria-busy'], ['ariaChecked', 'aria-checked'],
        ['ariaColCount', 'aria-colcount'], ['ariaColIndex', 'aria-colindex'],
        ['ariaColIndexText', 'aria-colindextext'], ['ariaColSpan', 'aria-colspan'],
        ['ariaCurrent', 'aria-current'], ['ariaDescription', 'aria-description'],
        ['ariaDisabled', 'aria-disabled'], ['ariaExpanded', 'aria-expanded'],
        ['ariaHasPopup', 'aria-haspopup'], ['ariaHidden', 'aria-hidden'],
        ['ariaInvalid', 'aria-invalid'], ['ariaKeyShortcuts', 'aria-keyshortcuts'],
        ['ariaLabel', 'aria-label'], ['ariaLevel', 'aria-level'], ['ariaLive', 'aria-live'],
        ['ariaModal', 'aria-modal'], ['ariaMultiLine', 'aria-multiline'],
        ['ariaMultiSelectable', 'aria-multiselectable'],
        ['ariaOrientation', 'aria-orientation'], ['ariaPlaceholder', 'aria-placeholder'],
        ['ariaPosInSet', 'aria-posinset'], ['ariaPressed', 'aria-pressed'],
        ['ariaReadOnly', 'aria-readonly'], ['ariaRelevant', 'aria-relevant'],
        ['ariaRequired', 'aria-required'], ['ariaRoleDescription', 'aria-roledescription'],
        ['ariaRowCount', 'aria-rowcount'], ['ariaRowIndex', 'aria-rowindex'],
        ['ariaRowIndexText', 'aria-rowindextext'], ['ariaRowSpan', 'aria-rowspan'],
        ['ariaSelected', 'aria-selected'], ['ariaSetSize', 'aria-setsize'],
        ['ariaSort', 'aria-sort'], ['ariaValueMax', 'aria-valuemax'],
        ['ariaValueMin', 'aria-valuemin'], ['ariaValueNow', 'aria-valuenow'],
        ['ariaValueText', 'aria-valuetext'],
    ];
    for (const [property, attribute] of ariaReflections) {
        Object.defineProperty(Element.prototype, property, {
            configurable: true, enumerable: true,
            get() {
                if (!(this instanceof Element)) throw new TypeError('Illegal invocation');
                return this.getAttribute(attribute);
            },
            set(value) {
                if (!(this instanceof Element)) throw new TypeError('Illegal invocation');
                if (value === null || value === undefined) this.removeAttribute(attribute);
                else this.setAttribute(attribute, value);
            },
        });
    }
