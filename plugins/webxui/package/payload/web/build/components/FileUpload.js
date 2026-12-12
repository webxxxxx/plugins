import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'label',
	'hint',
	'accept',
	'multiple',
	'maxSize',
	'disabled',
	'actions',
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

var root = $.from_html(`<p class="wx-upload-hint svelte-9ud7dv"> </p>`);
var root_1 = $.from_html(`<p class="wx-upload-error svelte-9ud7dv" role="alert"> </p>`);
var root_2 = $.from_html(`<li class="svelte-9ud7dv"><span class="wx-upload-name svelte-9ud7dv"> </span> <span class="wx-upload-size svelte-9ud7dv"> </span> <button type="button" class="wx-upload-remove svelte-9ud7dv">×</button></li>`);
var root_3 = $.from_html(`<ul class="wx-upload-list svelte-9ud7dv"></ul>`);
var root_4 = $.from_html(`<div><div class="wx-upload-label svelte-9ud7dv"> </div> <div role="button" data-upload-zone=""><input class="wx-upload-input svelte-9ud7dv" type="file" data-upload-input=""/> <span class="wx-upload-action"> </span></div> <!> <!> <!></div>`);

export default function FileUpload($$anchor, $$props) {
	$.push($$props, true);

	let label = $.prop($$props, 'label', 3, "上传文件"),
		hint = $.prop($$props, 'hint', 3, ""),
		accept = $.prop($$props, 'accept', 3, ""),
		multiple = $.prop($$props, 'multiple', 3, false),
		maxSize = $.prop($$props, 'maxSize', 3, 0),
		disabled = $.prop($$props, 'disabled', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 原生 accept 语法：`.png,image/*,application/pdf`。 */
	/** 单文件上限（字节）；0 表示不限制。 */
	let rootElement = $.state(void 0);

	let inputElement = $.state(void 0);
	let files = $.state($.proxy([]));
	let errorText = $.state("");

	function metaOf(file) {
		return { name: file.name, size: file.size, type: file.type };
	}

	function allowed(file) {
		if (accept().trim() === "") return true;

		const type = file.type;
		const name = file.name.toLowerCase();

		return accept().split(",").map((entry) => entry.trim().toLowerCase()).filter((entry) => entry !== "").some((entry) => entry.startsWith(".")
			? name.endsWith(entry)
			: entry.endsWith("/*") ? type.startsWith(entry.slice(0, -1)) : type === entry);
	}

	function handleFiles(incoming) {
		if (disabled()) return;

		const accepted = [];
		let rejection = null;

		for (const file of incoming) {
			if (!allowed(file)) {
				$$props.actions?.reject?.({ reason: "type", file: metaOf(file) });
				rejection ??= `不支持的文件类型：${file.name}`;

				continue;
			}

			if (maxSize() > 0 && file.size > maxSize()) {
				$$props.actions?.reject?.({ reason: "size", file: metaOf(file) });
				rejection ??= `文件超过 ${maxSize()} 字节：${file.name}`;

				continue;
			}

			accepted.push(file);
		}

		if (accepted.length > 0) {
			const next = multiple()
				? [...$.get(files), ...accepted.map(metaOf)]
				: accepted.map(metaOf).slice(-1);

			$.set(files, next, true);

			const payload = multiple() ? accepted.map(metaOf) : accepted.map(metaOf).slice(-1);

			$$props.actions?.select?.({ files: payload, count: payload.length });

			// A2UI payload 只放元数据；真实 File 走 DOM 事件桥，宿主据此上传。
			$.get(rootElement)?.dispatchEvent(new CustomEvent("webxui:file-select", {
				bubbles: true,
				detail: { files: multiple() ? accepted : accepted.slice(-1) }
			}));
		}

		// 有拒绝项时保留错误提示；只有全部成功才清空。
		$.set(errorText, rejection ?? (accepted.length > 0 ? "" : $.get(errorText)), true);
	}

	function resetInput() {
		if ($.get(inputElement) !== undefined) $.get(inputElement).value = "";
	}

	function removeAt(index) {
		$.set(files, $.get(files).filter((_, current) => current !== index), true);

		if ($.get(files).length === 0) $.set(errorText, "");
	}

	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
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
	));

	var div = root_4();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-upload',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-9ud7dv'
	);

	var div_1 = $.child(div);
	var text = $.only_child(div_1, true);
	var div_2 = $.sibling(div_1, 2);
	let classes;
	var input = $.child(div_2);

	$.bind_this(input, ($$value) => $.set(inputElement, $$value), () => $.get(inputElement));

	var span = $.sibling(input, 2);
	var text_1 = $.only_child(span, true);

	$.reset(div_2);

	var node = $.sibling(div_2, 2);

	{
		var consequent = ($$anchor) => {
			var p = root();
			var text_2 = $.only_child(p, true);

			$.template_effect(() => $.set_text(text_2, hint()));
			$.append($$anchor, p);
		};

		$.if(node, ($$render) => {
			if (hint() !== "") $$render(consequent);
		});
	}

	var node_1 = $.sibling(node, 2);

	{
		var consequent_1 = ($$anchor) => {
			var p_1 = root_1();
			var text_3 = $.only_child(p_1, true);

			$.template_effect(() => $.set_text(text_3, $.get(errorText)));
			$.append($$anchor, p_1);
		};

		$.if(node_1, ($$render) => {
			if ($.get(errorText) !== "") $$render(consequent_1);
		});
	}

	var node_2 = $.sibling(node_1, 2);

	{
		var consequent_2 = ($$anchor) => {
			var ul = root_3();

			$.each(ul, 23, () => $.get(files), (file, index) => file.name + file.size + index, ($$anchor, file, index) => {
				var li = root_2();
				var span_1 = $.child(li);
				var text_4 = $.only_child(span_1, true);
				var span_2 = $.sibling(span_1, 2);
				var text_5 = $.only_child(span_2);
				var button = $.sibling(span_2, 2);

				$.reset(li);

				$.template_effect(
					($0) => {
						$.set_text(text_4, $.get(file).name);
						$.set_text(text_5, `${$0 ?? ''} KB`);
						$.set_attribute(button, 'aria-label', `移除 ${$.get(file).name}`);
					},
					[() => Math.max(1, Math.round($.get(file).size / 1024))]
				);

				$.delegated('click', button, () => removeAt($.get(index)));
				$.append($$anchor, li);
			});

			$.reset(ul);
			$.append($$anchor, ul);
		};

		$.if(node_2, ($$render) => {
			if ($.get(files).length > 0) $$render(consequent_2);
		});
	}

	$.reset(div);
	$.bind_this(div, ($$value) => $.set(rootElement, $$value), () => $.get(rootElement));

	$.template_effect(() => {
		$.set_text(text, label());
		classes = $.set_class(div_2, 1, 'wx-upload-zone svelte-9ud7dv', null, classes, { 'is-disabled': disabled() });
		$.set_attribute(div_2, 'tabindex', disabled() ? -1 : 0);
		$.set_attribute(div_2, 'aria-disabled', disabled());
		$.set_attribute(input, 'accept', accept());
		input.multiple = multiple();
		input.disabled = disabled();
		$.set_text(text_1, disabled() ? "已禁用" : "点击选择，或拖拽文件到这里");
	});

	$.delegated('click', div_2, () => {
		if (!disabled()) $.get(inputElement)?.click();
	});

	$.delegated('keydown', div_2, (event) => {
		if (disabled() || event.key !== "Enter" && event.key !== " ") return;

		event.preventDefault();
		$.get(inputElement)?.click();
	});

	$.event('dragover', div_2, (event) => {
		if (disabled()) return;

		event.preventDefault();
	});

	$.event('drop', div_2, (event) => {
		if (disabled()) return;

		event.preventDefault();

		const dropped = event.dataTransfer?.files;

		if (dropped !== undefined && dropped.length > 0) handleFiles([...dropped]);
	});

	$.delegated('change', input, (event) => {
		const selected = event.currentTarget.files;

		if (selected !== null && selected.length > 0) handleFiles([...selected]);

		resetInput();
	});

	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown', 'change']);
