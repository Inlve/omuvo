import Markdown, { type Components } from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import rehypeKatex from 'rehype-katex';
import remarkGfm from 'remark-gfm';
import remarkMath from 'remark-math';

export default function MathMarkdown({
  text,
  components,
}: {
  text: string;
  components: Components;
}) {
  return (
    <Markdown
      skipHtml
      remarkPlugins={[remarkGfm, remarkMath]}
      rehypePlugins={[
        rehypeHighlight,
        [rehypeKatex, { output: 'mathml', trust: false, maxExpand: 1000, maxSize: 25 }],
      ]}
      components={components}
    >
      {text}
    </Markdown>
  );
}
