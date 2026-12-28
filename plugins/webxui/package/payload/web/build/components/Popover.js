import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { resolveFloatingPosition } from "./floating.js";
import { focusableWithin, trapTabKey } from "./focus.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'placement',
	'open',
	'modal',
	'actions',
	'trigger',
	'content',
	'style',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root = $.from_html(`<div class="wx-popover-panel svelte-xrh4aj" role="dialog" tabindex="-1" data-popover-panel=""><!></div>`);
var root_1 = $.from_html(`<div><div class="wx-popover-trigger svelte-xrh4aj" role="button" tabindex="0" aria-haspopup="dialog" data-popover-trigger=""><!></div> <!></div>`);

export default function Popover($$anchor, $$props) {
	$.push($$props, true);

	let nextId = 0;

	let placement = $.prop($$props, 'placement', 3, "bottom"),
		open = $.prop($$props, 'open', 15, false),
		modal = $.prop($$props, 'modal', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 可绑定开关；外部也能通过 dataModel 控制。 */
	/** modal 时启用 Tab 焦点陷阱。 */
	const panelId = `wx-popover-${++nextId}`;

	let wrapperElement = $.state(void 0);
	let panelElement = $.state(void 0);
	let previousFocus = null;
	let wasOpen = false;
	let actualPlacement = $.state($.proxy(placement()));
	let top = $.state(0);
	let left = $.state(0);

	function show() {
		if (open()) return;

		open(true);
		$$props.actions?.open?.({ open: true });
	}

	function hide() {
		if (!open()) return;

		open(false);
		$$props.actions?.close?.({ open: false });
	}

	function toggle() {
		if (open()) hide(); else show();
	}

	$.user_effect(() => {
		if (open() && !wasOpen) {
			wasOpen = true;
			previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;

			if (modal()) {
				const target = $.get(panelElement) === undefined ? null : focusableWithin($.get(panelElement))[0];

				(target ?? $.get(panelElement))?.focus?.();
			}
		} else if (!open() && wasOpen) {
			wasOpen = false;
			(previousFocus ?? $.get(wrapperElement))?.focus?.();
			previousFocus = null;
		}
	});

	$.user_effect(() => {
		if (!open()) return;

		const onPointerDown = (event) => {
			if (!(event.target instanceof Node)) return;
			if ($.get(wrapperElement)?.contains(event.target) === true) return;

			hide();
		};

		const onKeydown = (event) => {
			if (event.key === "Escape") hide();
		};

		document.addEventListener("pointerdown", onPointerDown);
		window.addEventListener("keydown", onKeydown);

		return () => {
			document.removeEventListener("pointerdown", onPointerDown);
			window.removeEventListener("keydown", onKeydown);
		};
	});

	$.user_effect(() => {
		if (!open() || $.get(wrapperElement) === undefined || $.get(panelElement) === undefined) return;

		const triggerRect = $.get(wrapperElement).getBoundingClientRect();
		const panelRect = $.get(panelElement).getBoundingClientRect();

		const position = resolveFloatingPosition(
			{
				top: triggerRect.top,
				left: triggerRect.left,
				width: triggerRect.width,
				height: triggerRect.height
			},
			{
				top: 0,
				left: 0,
				width: panelRect.width,
				height: panelRect.height
			},
			placement(),
			{ width: window.innerWidth, height: window.innerHeight }
		);

		$.set(actualPlacement, position.placement, true);
		$.set(top, position.top, true);
		$.set(left, position.left, true);
	});

	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));
	var div = root_1();

	$.attribute_effect(
		div,
		($0, $1) => ({ ...rest, class: 'wx-popover', style: $0, ...$1 }),
		[
			() => joinDeclarations(
				$.get(inlineStyle),
				boxStyleOf({
					width: $$props.width,
					height: $$props.height,
					minWidth: $$props.minWidth,
					minHeight: $$props.minHeight,
					maxWidth: $$props.maxWidth,
					maxHeight: $$props.maxHeight
				}),
				flexItemStyleOf({
					grow: $$props.grow,
					shrink: $$props.shrink,
					basis: $$props.basis,
					alignSelf: $$props.alignSelf,
					order: $$props.order,
					widthPercent: $$props.widthPercent,
					heightPercent: $$props.heightPercent
				})
			),
			() => accessibilityAttributes($$props.a11y)
		],
		void 0,
		void 0,
		'svelte-xrh4aj'
	);

	var div_1 = $.child(div);
	var node = $.child(div_1);

	$.snippet(node, () => $$props.trigger ?? $.noop);
	$.reset(div_1);

	var node_1 = $.sibling(div_1, 2);

	{
		var consequent = ($$anchor) => {
			var div_2 = root();
			let styles;
			var node_2 = $.child(div_2);

			$.snippet(node_2, () => $$props.content ?? $.noop);
			$.reset(div_2);
			$.bind_this(div_2, ($$value) => $.set(panelElement, $$value), () => $.get(panelElement));

			$.template_effect(() => {
				$.set_attribute(div_2, 'aria-modal', modal());
				$.set_attribute(div_2, 'id', panelId);
				$.set_attribute(div_2, 'data-placement', $.get(actualPlacement));
				styles = $.set_style(div_2, '', styles, { top: `${$.get(top)}px`, left: `${$.get(left)}px` });
			});

			$.delegated('keydown', div_2, (event) => {
				if (modal()) trapTabKey(event, $.get(panelElement));
			});

			$.append($$anchor, div_2);
		};

		$.if(node_1, ($$render) => {
			if (open()) $$render(consequent);
		});
	}

	$.reset(div);
	$.bind_this(div, ($$value) => $.set(wrapperElement, $$value), () => $.get(wrapperElement));

	$.template_effect(() => {
		$.set_attribute(div_1, 'aria-expanded', open());
		$.set_attribute(div_1, 'aria-controls', open() ? panelId : undefined);
	});

	$.delegated('click', div_1, toggle);

	$.delegated('keydown', div_1, (event) => {
		if (event.key !== "Enter" && event.key !== " ") return;

		event.preventDefault();
		toggle();
	});

	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
